---
type: concept
title: Economic Claim Levels
description: A ladder and audit posture for classifying DEOS/TMCTOL economic claims across formulas, simulations, runtime enforcement, governance dependency, and market assumptions.
locale: en
canonical_page_id: economic-claim-levels
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../AGENTS.md
  - resource: ../../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../../simulators/tmctol/README.md
status: stable
audience: newcomer
tags:
  - concept
  - economics
  - validation
  - claims
related:
  - Economic Thresholds
  - Invariant Map
  - Invariant and Threat Map
  - Three-Layer Validation
---

# Economic Claim Levels

## Summary

DEOS/TMCTOL claims should not mix math, simulation, implementation, governance, and market behavior in one sentence. This page introduces a wiki-local explanatory ladder for those evidence classes; the labels are not a canonical runtime or specification enum. The alignment audit separately keeps a small inventory of load-bearing economic claims with explicit proof kinds.

## Levels

| Level | Meaning | Example |
| --- | --- | --- |
| L0 | Formula-defined | TMC price follows the curve equation |
| L1 | Simulator-supported | Threshold holds in vectors |
| L2 | Runtime behavior | Code enforces a transition; tests cover specified cases |
| L3 | Governance-dependent | True inside bounded policy |
| L4 | Market assumption | Depends on users/liquidity/demand |

## Reading Rule

These categories are not a ranking of proof strength. A test establishes only the path and conditions it exercises, not every runtime execution or production qualification. A stronger-looking phrase is not a stronger claim. If a statement depends on market behavior, call it L4 even if the underlying formula is L0.

Example: floor mechanics can be formula-defined and simulator-supported, but user demand, arbitrage timing, or liquidity-provider behavior may still be L4 assumptions.

## Audit Inventory

The repository-local alignment layer also tracks selected economic claims in `economic-claims.json`. Each entry should point to evidence such as formulas, tests, runtime symbols, architecture claims, or guard scripts. The inventory is not a marketing checklist. Its job is to keep strong prose tied to falsifiable support and to make missing proof surfaces visible.

## Related

- [Economic Thresholds](economic-thresholds.en.md)
- [Invariant Map](invariant-map.en.md)
- [Invariant and Threat Map](invariant-map.en.md)
- [Three-Layer Validation](../three-layer-validation.en.md)
