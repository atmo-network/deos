---
type: overview
title: Governance
description: A newcomer-facing map of DEOS Governance as a bounded constitutional layer that separates protocol physics, strategic protection, tactical coordination, and live read-model truth.
locale: en
canonical_page_id: governance
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../template/pallets/governance/docs/specification.en.md
  - resource: ../../../../template/pallets/governance/docs/architecture.en.md
  - resource: ../../../../docs/deos/manifesto.en.md
status: stable
audience: newcomer
tags:
  - overview
  - governance
  - domains
related:
  - Governance Domains
  - Physics-First vs Politics-First
  - Staking
  - Core Terms
---

# Governance

## Summary

Governance is the process by which a DEOS economy authorizes the decisions its economic kernel cannot mechanize: parameter changes, treasury and liquidity policy, protocol upgrades, and admission of the actors allowed to participate. It is a bounded constitutional layer rather than a second economic engine — each decision belongs to a typed [governance domain](../concepts/governance-domains.en.md), runs on a primary and a protection track with explicit power and cadence, executes only through its declared payload authority, and has a domain-specific protection track. In the protocol domain, `$VETO` supplies protection without granting its holders agenda-setting power. Everything the protocol can decide by mechanism stays outside politics.

The whole subsystem is easiest to read through three separations:

- Strategy is not tactics;
- Approval is not protection;
- Live on-chain governance truth is not archive history.

## Current Shape

The current reference line uses explicit governance domains instead of one undifferentiated referendum pool. Each domain keeps its authority, payload families, cadence, and protection surface visible.

At overview level, the shape is:

- Strategic governance protects protocol and network-level subjects;
- Tactical governance handles narrower domain-local spending and coordination;
- A primary decision lane decides the proposal itself;
- A protection lane decides whether the proposal should be blocked or allowed through;
- Proposal payloads are typed rather than hidden inside opaque bytes;
- Every signed proposal requires its exact bounded typed preimage before admission, while hash-first submission remains an explicit administrative bootstrap/recovery exception;
- Signed admission carries a compact hash/domain/kind witness rather than charging the maximum proposal-preimage proof on every call; validation rechecks that witness against the exact stored preimage status before fees, and enactment reads the selected bytes through its separately measured path;
- Live governance UX reads bounded runtime views, while archive search and long timelines belong to indexed or materialized layers.

This is why DEOS Governance looks more like a constitutional layer above a deterministic kernel than a generic voting portal.

## Public Lifecycle

From a newcomer perspective, a proposal should be read as a typed lifecycle, not as a single yes/no event:

1. signed authoring notes the exact typed preimage before submission opens the item and its protection window;
2. ordinary primary voting starts after the configured lead-in;
3. approval can still wait through enactment delay;
4. execution can fail and that failure is visible state;
5. one approval record is reused through pending enactment and terminal enactment, while typed execution detail carries only the receipt or failure reason;
6. recent finalized outcomes retain explicit domain-plus-item identity on-chain only for bounded live observability.

The intent is honest live state, not an unbounded social archive inside runtime storage.

## Relationship to Staking

Governance can feed bounded participation-quality signals into staking rewards, but governance and staking remain separate subsystems. The connection means governance quality is economically relevant; it does not mean the staking pallet owns governance history or that governance stores infinite reward memory.

## Reading the Governance Cluster

Use the governance wiki cluster in this order:

1. [Governance](governance.en.md) — why the domain exists;
2. [Governance Domains](../concepts/governance-domains.en.md) — how one governance cell is typed;
3. [Physics-First vs Politics-First](../physics-vs-politics.en.md) — why protocol physics stays protected;
4. [Staking](staking.en.md) — where governance-conditioned reward signals meet staking;
5. [Core Terms](../core-terms.en.md) — recurring vocabulary.

## Current Limits

These are boundaries of what the current source and its evidence establish, not promises about a deployed network.

Pending execution and terminal history now have separate lifetimes. Approval reserves bounded pending and discovery capacity; rotating service preserves the original due epoch when an executor is unavailable. Cleanup admission precedes the effect, and execution/result/pending release commit atomically. Terminal retention starts at actual completion. Generic tests cover recovery and failure rollback. Native signed User-admission enactment passes on both named presets through ordinary maturity and the unchanged delay; this supplies minimal prepass context and does not prove complete consensus blocks or exact Wasm.

Native signed freeze/thaw also passes both presets without Root recovery, including thaw submission while frozen and the ordinary delay from actual approval. Disabled User admission, System identity and ledger-only fee collection are preserved. Full machine freeze and physical resource bindings remain open.

Four linked complete blocks per preset now pass native author/import replay around actual Governance thaw. Frozen Fee Sink state and its Deadline survive, the approved thaw commits, and cadence service resumes with User admission disabled and System identity preserved. The preceding history remains native preparation with a constructed parent, not a complete chain; exact Wasm, maximum geometry and physical qualification remain open.

## Related

- [Governance Domains](../concepts/governance-domains.en.md)
- [Physics-First vs Politics-First](../physics-vs-politics.en.md)
- [Staking](staking.en.md)
- [Core Terms](../core-terms.en.md)
