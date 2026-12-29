---
type: concept
title: Governance Domains
description: A governance domain is one typed governance cell inside the larger governance system. It binds the governed subject, voting and protection surfaces, valid payload families, cadence, and execution authority.
locale: en
canonical_page_id: governance-domains
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../template/pallets/governance/docs/specification.en.md
  - resource: ../../../../template/pallets/governance/docs/architecture.en.md
  - resource: ../../../../template/pallets/staking/docs/specification.en.md
  - resource: ../../../../docs/deos/framework-instance.contract.en.md
  - resource: ../../../../docs/deos/actors.integration.en.md
status: stable
audience: newcomer
tags:
  - concept
  - governance
  - domains
related:
  - Governance
  - DEOS Framework Overview
  - TMCTOL Standard
  - $BLDR Builder Economy
  - Staking
  - Read-Model Split
  - Physics-First vs Politics-First
  - Core Terms
---

# Governance Domains

## Summary

A governance domain is one typed governance cell inside DEOS Governance. It tells the runtime and the user what is governed, whose voting power counts, which protection surface can intervene, which proposal families are valid, and how far successful execution may reach.

[Governance](../overview/governance.en.md) explains the whole subsystem. This page explains the unit that keeps that subsystem from collapsing into one flat voting market.

## Domain Contract

A domain binds six things together:

- Governed subject;
- Primary voting surface;
- Protection voting surface;
- Valid payload kinds;
- Cadence rules;
- Maximum execution authority.

That contract turns governance from a vague social process into typed policy. It also keeps the four governance axes concrete: `GovernanceDomain`, `CadenceMode`, `ProposalPayloadKind`, and `ProtectionTrack`.

Two domains can therefore differ by who votes, who protects, which payloads are valid, whether the primary track is `Binary` or `Invoice`, whether signed public submission is open, whether fees or urgent handling apply, and which authority the payload can actually reach.

## Current Reference Shape

The current line makes two domain pairs especially visible:

- `Native + $VETO` for protocol and network strategy;
- `$BLDR + Native` for the flagship tactical domain.

Strategic proposals are protected by `$VETO`. The flagship tactical domain is protected by native staking weight. Those pairings are not symbolic: they define voting power, protection power, and legitimate execution reach.

The ordinary public cadence is currently shared:

- `3 day` lead-in;
- `7 day` protection window;
- `7 day` primary voting window;
- `3 day` enactment delay.

The signed path is bounded to `Intent` in allowed domains, tactical `$BLDR` `L2SignalToL1` and `L2TreasurySpend`, and protocol `L1RootAction`. Protocol `L1RootAction` and `Intent` require the signer to have nonzero primary-track power. `$VETO` remains protection-only and never grants proposal submission eligibility.

The reference constitution assigns `$VETO` the protocol protection role. The exact-unanimity contract for protocol `L1RootAction` compares `Pass` backing with the full eligible supply, but the reference runtime currently uses normalized protection power and exact unanimity is test-only. Normalization can differ from exact backing, so neither an exact unanimity guarantee nor a sole-holder bootstrap path is established by the current runtime. The named presets begin with zero `$VETO` supply and do not demonstrate funded protection.

## Tracks, Payloads, and Authority

Primary track shape is domain-owned. Some domains use a binary `Aye / Nay` family. The canonical tactical `$BLDR` treasury domain uses an invoice-shaped family: `Amplify`, `Approve`, `Reduce`, `Nay`. Tactical spending may need a payout scalar, not only yes/no approval. [$BLDR Builder Economy](builder-economy.en.md) follows that invoice path through labor funding, liquidity, and treasury execution.

Protection is also domain-shaped. A domain decides which protection surface is eligible, which veto thresholds matter, whether `Pass` can accelerate urgent handling, and how final protection gating is interpreted.

Execution authority is constrained by the domain. `L1RootAction` is strategic and Root-equivalent. `L2TreasurySpend` is domain-local treasury execution. `L2ParameterChange` must stay inside genuinely delegated domain-owned surfaces. `Intent` and `L2SignalToL1` stay advisory by contract.

Some tempting surfaces remain outside tactical-domain ownership: TMC launch physics, staking admin onboarding/recovery, Actors global controls, and asset-registry registration or migration. A tactical domain must use an explicit handoff such as `L2SignalToL1` instead of pretending it already owns those areas.

## Live Read Model

Domains also shape governance read-model output. Domain-aware runtime views expose bounded live truth such as proposal status, timing, tally interpretation, execution authority, submission authority, opening-fee truth, payload availability, and recent finalized detail.

That makes domains visible both in the constitutional model and in the product surface.

## Mental Model

Read a governance domain through five questions:

1. Whose problem is this?
2. Whose votes count here?
3. Who can constitutionally block it?
4. What payload is valid here?
5. How far can successful execution reach?

## Related

- [Governance](../overview/governance.en.md)
- [DEOS Framework Overview](../overview/deos-framework.en.md)
- [TMCTOL Standard](tmctol-standard.en.md)
- [$BLDR Builder Economy](builder-economy.en.md)
- [Staking](../overview/staking.en.md)
- [Read-Model Split](read-model-split.en.md)
- [Physics-First vs Politics-First](../physics-vs-politics.en.md)
- [Core Terms](../core-terms.en.md)
