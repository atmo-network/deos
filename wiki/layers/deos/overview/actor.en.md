---
type: overview
title: AA-Actor
description: DEOS Actors is the bounded runtime actor system, while an AA-Actor is one concrete bounded execution instance. Each instance follows one typed Actor Contract with ordered Steps.
locale: en
canonical_page_id: actor
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../template/pallets/actors/docs/specification.en.md
  - resource: ../../../../template/pallets/actors/docs/architecture.en.md
  - resource: ../../../../docs/deos/actors.integration.en.md
  - resource: ../../../../docs/deos/core.architecture.en.md
status: stable
audience: newcomer
tags:
  - overview
  - actor
  - automation
related:
  - Actors System
  - Token-Driven Automation
  - Routing and Minting Loop
  - Governance
  - Core Terms
---

# AA-Actor

## Summary

`DEOS Actors` is the bounded runtime actor system. An `AA-Actor` is one bounded execution instance inside that system.

Use [Actors System](actor-system.en.md) for the system-level view. This page focuses on the single actor abstraction.

## Actor Contract

A useful mental model is:

```text
one sovereign account + one trigger surface + one bounded Actor Contract
```

An actor has its own account, schedule or trigger, Actor Contract, lifecycle rules, and failure behavior. Instead of scattering recurring economic logic across special-purpose pallets, DEOS can express bounded behavior as typed Steps under explicit runtime limits.

The stable contract emphasizes:

- Deterministic behavior for the same state and block context;
- Bounded work;
- Static ordered Steps without Task-authored workflow memory;
- Sparse scheduler-owned progress only while a Mutable actor is suspended;
- Predictable failure outcomes;
- Close deletes process state without automatically transferring or unwinding custody.

Actors are runtime infrastructure, not loose scripting.

A Mutable actor can assign `RetryLater` to a step whose adapter may report a Temporary failure. Actors then stores only the unresolved cursor and bounded attempt state, preserving successful earlier steps without turning the Actor Contract into mutable code. A Permanent failure terminates the cycle under `AbortCycle` or `RetryLater`; `ContinueNextStep` records the failure and advances or completes. Cancellation deletes progress without compensating committed effects. Immutable actors cannot use `RetryLater`.

## Actor Classes and Uses

The specification distinguishes two broad classes:

- `User Actors`: user-fee model and owner-slot rules;
- `System Actors`: governance-created actors used for protocol automation.

In the current reference line, actors support liquidity provisioning, burning/buyback flows, treasury split routing, bucket hold or unwind behavior, and user-defined bounded task pipelines. Most protocol-owned execution is realized as System Actors.

## Triggers and Actor Contract Shapes

Actors can run from schedules, manual triggers, or balance-ingress address events. Matching balance ingress can signal readiness, but credit alone does not guarantee a cycle or its effects. A User Actor pays for useful readiness, then separately admits and pays for Opening and admits Action attempts. A committed attempt that invokes a Task incurs its actual Action fee; a rolled-back attempt does not. The ordinary fee for a signed call is separate.

Common Actor Contract shapes include:

- Timer-driven burning: swap collected fees into Native, then burn;
- Balance-triggered liquidity: react to foreign collateral arrival, swap part of it, then add liquidity.

In all cases the actor remains inside the full Actors contract: deterministic scheduling, cooldowns, fee admission, lifecycle rules, and bounded execution.

## Why Actors Matter

Actors turn economic coordination into explicit runtime behavior. They connect minting, routing, buckets, treasury actions, and governance-owned operations without forcing every recurring flow into custom pallet code.

The [Actor Wakeup Chain](../concepts/end-to-end-flows.en.md#actor-wakeup-chain) illustrates when one actor's transfer can signal another actor.

## Related

- [Actors System](actor-system.en.md)
- [Token-Driven Automation](../concepts/token-driven-automation.en.md)
- [Routing and Minting Loop](../concepts/routing-and-minting-loop.en.md)
- [Governance](governance.en.md)
- [Core Terms](../core-terms.en.md)
