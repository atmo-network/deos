---
type: concept
title: Token-Driven Automation
description: DEOS expresses recurring protocol behavior as bounded Actor Contracts triggered by balances and schedules. Each ordered Step carries a typed runtime Task and an optional Precondition.
locale: en
canonical_page_id: token-driven-automation
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../docs/deos/core.architecture.en.md
  - resource: ../../../../template/pallets/actors/docs/specification.en.md
  - resource: ../../../../docs/deos/actors.integration.en.md
  - resource: ../../../../docs/deos/oracle.integration.en.md
  - resource: ../../../../README.md
status: stable
audience: newcomer
tags:
  - concept
  - actor
  - automation
related:
  - DEOS Framework Overview
  - Actors System
  - AA-Actor
  - TMCTOL Standard
  - Read-Model Split
  - Core Terms
---

# Token-Driven Automation

## Summary

DEOS models protocol behavior as a token-driven economic automaton. Instead of centering everything on admin calls, it tries to express recurring economic actions as bounded state transitions coordinated by balance ingress and timers and carried out through typed Actor Contracts.

The main execution system for that model is `pallet-deos-actors`, which hosts both system actors and user actors.

## The Core Coordination Rule

A simple way to read the architecture is:

`Matching ingress → readiness → admitted cycle and Action → observable balance/state result`

Actors separates ordinary balance credit from execution influence. Source and asset filters decide whether ingress triggers an actor, while funding policy decides whether provenance updates funding snapshots. Timers and manual signals provide additional bounded trigger paths. For a User Actor, useful readiness is charged separately from Pipeline Opening and each invoked Action; block capacity is admitted separately from payment.

## Why This Model Exists

The model gives the runtime one reusable way to express flows such as:

- Burning collected fees
- Provisioning liquidity
- Splitting emissions across treasury destinations
- Holding bucket liquidity and activating only production-admissible policies
- Running deterministic task pipelines under bounded scheduler control

In the current reference line, most shipped protocol automation uses System Actors. Dedicated pallets still own minting, routing, staking, balances, and AMM mechanics.

## Stable Actors Properties

The specification keeps a few guarantees central:

- Deterministic behavior for identical state and block context
- Bounded work with explicit limits
- Static ordered Steps whose absent or bounded-DNF `Precondition` only executes or skips the current Step; Predicates cannot create branches or choose successors
- Fieldless `StopCycle` as the sole explicit successful terminal task, with visible error-policy fall-through rather than hidden control flow
- No task-authored workflow memory; Mutable-only sparse Continuation records unresolved suffix progress
- Predictable outcomes such as deferred, skipped, failed, suspended, cancelled, or closed
- No automatic refund fan-out when an actor is destroyed

## Why Provenance-Aware Ingress Matters

An actor can accept ordinary transfers without granting every sender trigger or funding authority. Configured source/asset filters and funding policy make that influence explicit rather than assuming every deposit has the same meaning.

Unexpected transfers remain real sovereign-account balances, but they become burns, liquidity, or treasury inputs only when a task in an admitted cycle actually consumes them. This distinction prevents donation sensitivity from becoming hidden execution authority.

## Relationship to TMCTOL

In the current reference line, TMCTOL uses Actors for recurring runtime automation that existing tasks and adapters can express safely. The math lives in the standard, dedicated pallets own economic primitives, and Actor Contracts own bounded orchestration. The optional Bucket B/C/D unwind uses separate admitted cycles for LP transfer and removal by the paired Treasury; the dormant plans require governance activation.

## Related

- [DEOS Framework Overview](../overview/deos-framework.en.md)
- [Actors System](../overview/actor-system.en.md)
- [AA-Actor](../overview/actor.en.md)
- [TMCTOL Standard](tmctol-standard.en.md)
- [Read-Model Split](read-model-split.en.md)
- [Core Terms](../core-terms.en.md)
