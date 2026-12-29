---
type: concept
title: Invariant and Threat Map
description: A compact map of core DEOS/TMCTOL invariants, threat shapes, owner surfaces, validation routes, governance mutability, and failure modes.
locale: en
canonical_page_id: invariant-map
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../AGENTS.md
  - resource: ../../../../docs/deos/tmctol.specification.en.md
  - resource: ../../../../docs/deos/core.architecture.en.md
  - resource: ../../../../template/pallets/router/docs/architecture.en.md
  - resource: ../../../../template/pallets/actors/docs/specification.en.md
  - resource: ../../../../docs/deos/actors-resource-policy.specification.en.md
  - resource: ../../../../template/pallets/asset-registry/docs/architecture.en.md
  - resource: ../../../../template/pallets/governance/docs/specification.en.md
  - resource: ../../../../web-client/docs/architecture.en.md
status: stable
audience: developer
tags:
  - concept
  - invariants
  - validation
  - governance
  - threat-model
  - security
related:
  - Economic Claim Levels
  - Three-Layer Validation
  - TMCTOL Standard
  - Governance Domains
---

# Invariant and Threat Map

## Summary

This page maps important DEOS/TMCTOL invariants and threats to their owner surface, validation route, governance mutability, and main failure mode. It is intentionally denser than a narrative overview.

| Invariant | Owner | Validation | Governance | Failure |
| --- | --- | --- | --- | --- |
| TMC integral pricing | TMC | simulator + tests | no post-launch | wrong mint price |
| Unidirectional minting | TMC | pallet + runtime | no | reserve extraction |
| Router fee capture + burn flow | Router + Actors | runtime + bench | bounded config | noncanonical path or actor liveness |
| Actors bounded work and signal durability | Actors | generated fixed-base weights + transactional ingress + adversarial scheduler tests | typed funding authority | overweight work, partial funding, lost signal, or stuck graph |
| TOL bucket topology | TOL + Actors | sim + runtime | explicit plans | provenance or activation drift |
| Asset identity bijection | Registry | runtime tests | registration and linking; reference remapping disabled | identity drift |
| Staking share accounting | Staking | pallet + runtime | no override | receipt dilution |
| Governance domain authority | Governance | tests + review | explicit policy | authority creep |
| Read-model honesty | Client/docs | DAG + wiki + validate | no | false chain truth |
| Wiki trust boundary | Wiki/client | trust validator | no | unsafe rendering |

## Central Threats

| Threat | Shape | Mitigation | Owner |
| --- | --- | --- | --- |
| Reserve commitment weakened | authorized policy redirects or unwinds reserves | typed domain authority, protection, and explicit instance policy | governance/spec |
| Noncanonical swap path | lower-level conversion avoids router fee flow | canonical client gateway, explicit scope, and runtime audits; not a universal call barrier | router/runtime |
| Bucket misuse | provenance or activation state collapses | segmented accounts, explicit plans, and readiness gates | TMCTOL + Actors |
| Indexer truth confusion | archive shown as truth | provenance badges | client/docs |
| Collator trust phase | trust mistaken as permissionless | launch-line constraint | runtime/ops |
| Actor graph stuck | late enqueue, pause/cooldown/window miss, insufficient hook reserve, outage, or oracle gap | durable Service eligibility, generated base admission, separate resource domains, and bounded retry | Actors |
| Parameter griefing | params leave assumptions | bounded settings | runtime/gov |
| LP valuation attack | LP overvalued/double-counted | conservative custody | staking/gov |
| Frontend provenance lie | UI hides data class | read-model contract | web client |

## Use

When a change touches one of these rows, validate the owner surface first and then escalate to the next layer if the change crosses math, runtime, client, or governance boundaries.

A threat is not “solved” just because a page mentions it. It is controlled only when the owner surface has a bounded mechanism and validation route.

## Related

- [Economic Claim Levels](economic-claim-levels.en.md)
- [Three-Layer Validation](../three-layer-validation.en.md)
- [TMCTOL Standard](tmctol-standard.en.md)
- [Governance Domains](governance-domains.en.md)
