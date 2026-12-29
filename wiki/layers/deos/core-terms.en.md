---
type: glossary
title: Core Terms
description: A compact glossary for the most important DEOS and TMCTOL terms. Use this page first when project vocabulary, abbreviations, framework-versus-standard naming, frontend architecture terms, wiki roles, or status surfaces feel ambiguous.
locale: en
canonical_page_id: core-terms
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../README.md
  - resource: ../../../docs/deos/README.md
  - resource: ../../../BACKLOG.md
  - resource: ../../../CHANGELOG.md
  - resource: ../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../docs/deos/core.architecture.en.md
  - resource: ../../../template/pallets/actors/docs/specification.en.md
  - resource: ../../../template/pallets/staking/docs/specification.en.md
  - resource: ../../../template/pallets/router/docs/specification.en.md
  - resource: ../../../template/pallets/governance/docs/specification.en.md
  - resource: ../../../template/pallets/governance/docs/architecture.en.md
  - resource: ../../../docs/deos/read-model.contract.en.md
  - resource: ../../../web-client/docs/architecture.en.md
  - resource: ../../../web-client/README.md
status: stable
audience: newcomer
tags:
  - glossary
  - terminology
related:
  - DEOS Framework Overview
  - TMCTOL Standard
  - Token-Driven Automation
  - Governance
  - Governance Domains
  - $BLDR Builder Economy
  - Read-Model Split
  - Generated Wiki
  - Development Status
  - Newcomer FAQ
---

# Core Terms

## Summary

This glossary is a lookup surface, not a second explanation layer. Each term stays short and points outward through related pages for full context.

## Terms

### DEOS

`Deterministic Economic Operating System`. The framework identity for the repository and reference stack.

### TMCTOL

`Token Minting Curve + Treasury-Owned Liquidity`. The current flagship economic standard running on DEOS.

### TMC

`Token Minting Curve`. The mint-only linear issuance mechanism that defines the current price ceiling for new supply.

### TOL

`Treasury-Owned Liquidity`. The asset-scoped topology through which a treasury owns protocol liquidity and related strategic capital. Anchors, bucket families, and independent treasury owners are configuration.

### Actors

`DEOS Actors`. This names the full runtime system: the pallet, scheduler, lifecycle rules, and execution environment.

### AA-Actor

One concrete bounded runtime instance inside the broader Actors system.

### Actor Contract

The complete typed behavior installed for an Active actor: schedule, ordered `ContractSteps`, funding policy, and completion policy.

### Step

One fixed ordered row in `ContractSteps`, containing an optional `Precondition`, one Task, and one error policy.

### Actor Control

The component-wise hard-ceiling resource domain for Actor-specific detection, materialization, current-Step evaluation, Service ring and deadline movement, lifecycle bookkeeping, and bounded cleanup. It receives at most one third of schedulable block `Weight`.

### Shared Economic Execution

The component-wise resource domain for ordinary external economic calls and Actor Task effects. It receives the schedulable block `Weight` left after Actor Control.

### Economic Zipper

The work-conserving split of Shared Economic Execution into equal Actor-effect and signed-user base turns. Either side may use the other's idle remainder, but not its guaranteed turn under simultaneous saturation.

### Block-Paced Execution

The causal rule that one Actor commits at most one Step per block and readiness observed in block `N` becomes eligible no earlier than `N + 1`.

### Active Frontier

The bounded set of identities that currently own an active Contract and scheduling topology. Per-block work does not scan dormant identities.

### Hot/Cold Contract

The storage topology that keeps compact scheduling and run authority hot while authored Contract bodies and bounded Step chunks remain cold until their current fragment is needed.

### Precondition

The optional bounded DNF gate on one Step. Absence is the sole unconditional form.

### Predicate

One atomic test inside a Precondition. Every admitted predicate is evaluated immediately before its Step against current state, including prior committed Steps.

### `SecurityEpoch`

The staking security and reward identity, exactly equal to the host `SessionIndex`.

### `NativeSecurityMode`

The single code-level staking mode: `TrustedSet` or `LpBackedSelection`.

### `FailureClass`

The canonical concept for a typed failure-cause category. DEOS Router retains the concrete stable code identifier `RouterFailureClass`; the cause remains independent from whether another attempt is permitted.

### `RetryDisposition`

The canonical retry-policy fact attached to a failure. DEOS Router uses `RetryDisposition`; Actors retains its stable package-local `RetryClass` code identifier.

### Fee Sink

The canonical destination that collects transaction, Actor-execution, governance-opening, and XCM-execution fees before later allocation. DEOS Router trading fees instead follow the Burn Actor path.

### DEOS Router

The bounded route-selection mechanism for protocol trades and fee flow.

### Balance Ingress

The token-driven trigger where assets arriving in the system can drive the next deterministic state transition.

### Governance

The bounded process by which a DEOS economy authorizes what its economic kernel cannot mechanize: parameters, treasury and liquidity policy, upgrades, and participant admission. Each decision runs inside a typed domain on a primary and a protection track, executes only within its declared payload authority, and never overrides protocol physics.

### Governance Domain

One typed governance cell binding subject, power surface, payload family, cadence, and execution authority.

### Primary Track

The proposal-decision lane, either binary or invoice-shaped depending on domain and payload.

### Protection Track

The constitutional `Veto / Pass` lane, separate from ordinary proposal approval.

### Proposal Payload Kind

The typed category of action a governance proposal wants to authorize.

### Execution Authority

The authority level a successful governance payload may reach when enacted.

### GovXP

A bounded governance-participation signal for reward or reputation logic.

### Canonical Projection

A bounded on-chain view intended for direct client consumption as part of the live protocol contract.

### Materialized View

An indexed or externally reconstructed view used for archive, search, dashboards, or analytics rather than bounded consensus truth.

### Native / `$NTVE`

The sovereign base token of the current reference line.

### `$VETO`

The protection token used for the strategic constitutional surface on the current line.

### `$BLDR`

The flagship tactical governance and builder-coordination token on the current line. See [$BLDR Builder Economy](concepts/builder-economy.en.md).

### `BLDR Anchor`

The sole immutable System Actor owner of protocol-created `$NTVE/$BLDR` LP. The second-order `$BLDR` topology has no A/B/C/D bucket family, so the owner carries no bucket-letter qualifier.

### `stXXX`

Transferable staking receipts representing share-based ownership in staking pools.

### UI Kit

The repository-local frontend presentation kit for reusable UI primitives.

### Domain DAG

The web-client ownership discipline and validator for import direction, headers, and boundary drift.

### Widget

A browser-facing product surface such as swap, wallet, staking, governance, chart, automation, log, account, settings, status, or wiki reading.

### Layout

The web-client subsystem that arranges panes, tabs, reserved lanes, header, footer, and sidebar without becoming a product domain.

### Generated Wiki

The self-contained `/wiki` interpretation layer for onboarding, navigation, metadata consumption, and frontend rendering.

### Reading Path

A role-based wiki route for a specific task, such as economics, runtime, governance, client, status, or tooling work.

### Architecture Document

A release-agnostic implementation mirror for a shipped subsystem.

### `BACKLOG.md`

The canonical open-work file for closable deliverables, explicit gates, and bounded epics.

### `CHANGELOG.md`

The canonical completed-delivery and release-history file.

### Development Status

The wiki current-state map for baseline domains, active focus, open boundaries, and gated work.

## Related

- [DEOS Framework Overview](overview/deos-framework.en.md)
- [TMCTOL Standard](concepts/tmctol-standard.en.md)
- [Token-Driven Automation](concepts/token-driven-automation.en.md)
- [Governance](overview/governance.en.md)
- [Governance Domains](concepts/governance-domains.en.md)
- [$BLDR Builder Economy](concepts/builder-economy.en.md)
- [Read-Model Split](concepts/read-model-split.en.md)
- [Generated Wiki](concepts/generated-wiki.en.md)
- [Development Status](status.en.md)
- [Newcomer FAQ](newcomer-faq.en.md)
