---
type: getting-started
title: Partner Pitch
description: A concise external pitch for partner teams evaluating DEOS as a forkable foundation for deterministic protocol economies.
locale: en
canonical_page_id: partner-pitch
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../README.md
  - resource: ../../../../AGENTS.md
  - resource: ../../../../docs/deos/manifesto.en.md
  - resource: ../../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../../docs/deos/framework-distribution.en.md
status: stable
audience: partner
tags:
  - onboarding
  - positioning
  - partners
  - adoption
related:
  - DEOS in 60 Seconds
  - Forking DEOS
---

# Partner Pitch

## One sentence

DEOS gives partner teams a forkable runtime foundation where treasury behavior is not a committee habit, but a set of deterministic economic circuits.

## The problem

Most token economies start with a promise: the team will manage treasury funds, liquidity, emissions, incentives, upgrades, and governance responsibly.

That promise is fragile. It depends on discretionary operators, off-chain coordination, incomplete dashboards, and political interpretation during stress.

DEOS changes the default. It moves the core economic loop into the runtime: minting, protocol-owned liquidity, routing, staking, governance boundaries, and automated actors become explicit protocol surfaces.

## What a partner gets

A partner fork does not start from a blank chain template. It starts from a reference framework with:

- Runtime pallets for asset identity, routing, staking, governance, TMC, and Actors automation
- TMCTOL as the first economic standard: mint-only curve, treasury-owned liquidity, fee burn, bucketed policy, and bounded governance
- A reference client that separates direct on-chain truth from materialized views
- Development scripts and validation gates for docs, wiki, and runtime work
- Architecture and specification docs that explain what is contract, implementation, or roadmap

## What you can change safely

Partner value comes from changing the downstream product layer without weakening the protocol substrate.

Good first changes:

- Product narrative, ecosystem thesis, and dApp roadmap
- Launch parameters after simulator validation
- Client copy, onboarding, and visual identity
- Governance handoff plan and operator runbooks
- Materialized/indexed views for dashboards, search, and analytics

Changes that need protocol review:

- Curve physics, bucket accounting, reserve semantics, or guarantee wording
- Governance protection-track authority
- Runtime read-model boundaries
- Collator/security assumptions and reward routing

## Why it matters

The pitch is not “price goes up.”

The pitch is: economic claims become bounded, inspectable, and forkable. A partner team can still choose product narrative, dApps, ecosystem culture, and launch policy, but the core treasury/liquidity machine is no longer hidden in ad-hoc operations.

## Evaluation route

For a short partner pass, read three pages in order:

1. [DEOS in 60 Seconds](deos-in-60-seconds.en.md) — core meme;
2. [Executive Summary](executive-summary.en.md) — shipped state and adoption boundary;
3. [Forking DEOS](../forking-deos.en.md) — smallest credible fork shape and validation boundary.

## What DEOS does not remove

The current source distribution excludes network launch and upgrade submission; downstream production networks must wait for DEOS 1.0 or later. DEOS does not remove market risk, product risk, community risk, launch execution risk, or governance responsibility. It makes the protocol-managed part of the economy explicit enough to inspect, test, fork, and constrain.

## Next pages

- [DEOS in 60 Seconds](deos-in-60-seconds.en.md)
- [Forking DEOS](../forking-deos.en.md)
