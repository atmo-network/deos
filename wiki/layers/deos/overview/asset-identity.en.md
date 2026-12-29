---
type: overview
title: Asset Identity
description: The asset registry is DEOS's foreign-asset identity layer. It turns XCM locations into stable runtime asset identities, retains a bidirectional mapping independently of location-derived IDs, and keeps foreign assets inside a dedicated namespace so the rest of the runtime can treat them as first-class economic inputs.
locale: en
canonical_page_id: asset-identity
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../template/pallets/asset-registry/docs/architecture.en.md
  - resource: ../../../../docs/deos/core.architecture.en.md
  - resource: ../../../../docs/deos/actors.integration.en.md
  - resource: ../../../../docs/deos/xcm-custody.contract.en.md
status: stable
audience: newcomer
tags:
  - overview
  - assets
  - xcm
related:
  - Routing and Minting Loop
  - Staking
  - Core Terms
  - Newcomer FAQ
---

# Asset Identity

## Summary

The asset registry is the runtime's foreign-asset gateway. Its job is not to decide treasury or liquidity policy, but to give foreign assets stable identities inside the local runtime.

That identity layer is important because the router, staking, liquidity flows, and other economic subsystems need a consistent way to refer to outside assets.

## What the Registry Does

The registry maps XCM `Location` values to runtime `AssetId` values and persists that mapping in storage.

Automatic registration uses the host’s configured ID generator once. The registry also supports an explicit foreign ID or linking an existing eligible class. It checks collisions and stores both directions of the mapping.

## Why Pure Hashing Is Not Enough

A pure hash-only model would break when XCM location encodings change across versions. The same conceptual foreign asset could end up with a new hash just because its serialized location changed.

The stored mapping keeps the local ID independent of repeated derivation. A changed location still needs an authorized remapping; the reference runtime currently disables it, even for Root.

## Namespace Discipline

Foreign assets live in a dedicated `0xF...` namespace under the broader DEOS bitmask asset taxonomy. That separation helps prevent collisions with local protocol assets, LP assets, and staking receipts.

## Why This Matters for the Rest of the Runtime

Registration establishes identity, not delivery, reserve trust, a pool, a curve, or permission to use an asset in every flow. Other runtime rules and configured adapters govern routing, pool creation, burning, and settlement. Even when a host enables remapping, retaining the ID alone does not translate pending messages or establish entitlement to held funds.

The asset registry is therefore an identity layer that enables economic composition without itself becoming a policy engine.

## Related

- [Routing and Minting Loop](../concepts/routing-and-minting-loop.en.md)
- [Staking](staking.en.md)
- [Core Terms](../core-terms.en.md)
- [Newcomer FAQ](../newcomer-faq.en.md)
