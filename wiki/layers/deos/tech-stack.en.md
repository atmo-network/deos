---
type: implementation
title: Tech Stack
description: Overview of the underlying technologies that power the DEOS framework, including Polkadot SDK and SvelteKit.
locale: en
canonical_page_id: tech-stack
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../docs/deos/core.architecture.en.md
  - resource: ../../../template/Cargo.toml
  - resource: ../../../docs/deos/framework-distribution.en.md
  - resource: ../../../template/runtime/src/lib.rs
  - resource: ../../../web-client/package.json
  - resource: ../../../web-client/docs/architecture.en.md
  - resource: ../../../simulators/tmctol/README.md
  - resource: ../../../scripts/README.md
status: stable
audience: developer
tags:
  - implementation
  - tech-stack
  - architecture
related:
  - Repository Structure
  - Runtime Patterns
---

# Tech Stack

## Summary

The DEOS framework is built on top of modern blockchain and web technologies. The core runtime leverages the Polkadot SDK (formerly Substrate), while the frontend uses SvelteKit for high-performance reactive interfaces.

## Blockchain Layer (L1)

### Polkadot SDK

DEOS is built as a Parachain runtime using the Polkadot SDK. The workspace selects `polkadot-stable2612` through the exact SDK `2612.0.0` umbrella.

- **Language**: Rust
- **Macro System**: `frame::v2` for strongly typed pallet definitions
- **Benchmarking**: `frame_benchmarking::v2`
- **Execution**: WebAssembly (Wasm) runtime

### Omni Node Architecture

DEOS uses the Omni Node deployment architecture. The repository does not maintain a custom node crate. A separately qualified Omni Node and operator setup would be needed to run a network; the current source distribution excludes network launch.

### XCM (Cross-Consensus Messaging)

Foreign assets are integrated via XCM v5, mapped through the internal Asset Registry to create stable local `AssetId` values.

## Simulation Layer

The economic proving ground (`/simulators/tmctol`) is written in standard **JavaScript** with heavy use of `BigInt` to ensure math correctness before Rust implementation.

## Reference Client Layer

The DEOS Reference Client is lightweight, reactive, and on-chain-first while explicitly modeling session-derived and materialized data boundaries.

- **Framework**: SvelteKit
- **Language**: TypeScript
- **State Management**: Reactive stores for bounded on-chain data

## Automation and Tooling

- **Scripts**: Standard Bash (`.sh`) for operational workflows

## How to Use This Page

Use this page as the implementation stack map after you know which domain you are changing. It tells you which technology boundary you are entering before you choose validation depth or edit a repository surface.

## Related

- [Repository Structure](repository-structure.en.md)
- [Runtime Patterns](overview/runtime-patterns.en.md)
- [Three-Layer Validation](three-layer-validation.en.md)
- [Reference Client](overview/reference-client.en.md)
- [Scripts Layer](scripts-layer.en.md)
