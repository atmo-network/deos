# Asset Registry: Digital Twin Architecture

> **On-Chain Account** (PalletId: `assetreg`)
>
> - SS58: `5EYCAe5fj8dBvWz8Un9gAkZKFqRiKaxdbjQHMLr33ZUfT78H`
> - Hex: `0x6d6f646c61737365747265670000000000000000000000000000000000000000`

## Executive Summary

The Asset Registry is the `Foreign Asset Gateway` that bridges XCM locations into the runtime's native asset system. It maintains a persistent bidirectional mapping between XCM `Location` identifiers and deterministic `AssetId` values, creating a stable digital twin for every registered foreign asset.

It implements a `Hybrid Registry Pattern`: deterministic ID generation via BLAKE2 hashing at registration time, combined with persistent bidirectional storage for XCM location-key resilience and O(1) inverse lookup. Once registered, foreign assets become first-class citizens in `pallet-assets`, enabling seamless integration with the Router, Burn Actor, and liquidity-provisioning actors.

## Architecture Overview

### Design Philosophy

1. `Deterministic ID Generation`: BLAKE2 hash of XCM Location → 32-bit index with 0xF type prefix
2. `Bidirectional Identity`: the live contract persists both `Location -> AssetId` and `AssetId -> Location`
3. `XCM Version Resilience`: storage persistence survives Location encoding changes (v4 → v5)
4. `Namespace Safety`: bitmask classification prevents foreign/local/LP/native collisions
5. `Host Location Safety`: `ReservedLocations` prevents host-owned locations such as Native `Here` from entering the foreign bijection through registration, linking, or migration
6. `Governance Control`: all registration requires `RegistryOrigin` (Root/Governance)

### Architectural Boundary

Asset Registry is primarily an identity/namespace layer, not a policy engine.

- `In scope`: asset identity, deterministic IDs, XCM mapping persistence, migration
- `Out of scope`: treasury policy, emission policy, bucket governance logic
- `Runtime glue`: optional callback can notify economic pallets that a token was registered (idempotent domain bootstrap)

Token lifecycle orchestration remains documented in `core.architecture.en.md` and executed by runtime policy wiring across economic pallets.

`TokenDomainHook` is a host-supplied boundary after identity publication. The unit implementation adds no child work; a nonunit implementation may perform additional work or reject. Registration and linking do not hardcode curve creation, treasury policy or Actor activation. Concrete reference-runtime composition belongs in the integration owner.

### System Architecture

```mermaid
graph TD
    XCM[XCM Message<br/>with Foreign Asset] -->|Location| Converter[LocationToAssetId<br/>Converter]

    Converter -->|O1 Lookup| Storage[ForeignAssetMapping<br/>Storage]
    Storage -->|AssetId: 0xF...| Runtime[Runtime<br/>pallet-assets]

    Gov[Governance] -->|register_foreign_asset| Registry[Asset Registry Pallet]

    subgraph "Registration Flow"
        Registry -->|1. Location| Generator[AssetIdGenerator<br/>BLAKE2 Hash]
        Generator -->|2. Derive ID| Validator{Validate<br/>0xF Bitmask}
        Validator -->|3. Persist both mappings| Storage
        Storage -->|4. Root create then metadata| PAssets[pallet-assets]
        PAssets -->|5. TokenDomainHook| Hook[Host callback]
        Hook -->|6. Emit Event| Event[ForeignAssetRegistered]
    end

    Runtime -->|Available to| Router[DEOS Router]
    Runtime -->|Available to| BurnActor[Burn Actor]
    Runtime -->|Available to| LiquidityActor[Liquidity Actor]
```

## Core Logic: The Hybrid Registry Pattern

### Registration Flow

`ID Generation (Deterministic)`:

1. Encode XCM `Location` to SCALE bytes
2. Hash with BLAKE2-256 → 32-byte digest
3. Extract first 4 bytes as u32 (little-endian)
4. Apply FOREIGN type mask: `TYPE_FOREIGN | (derived_id & MASK_INDEX)`
   - Result: `0xF000_0000 | 28-bit index` → `0xFXXX_XXXX`

`Validation`:

1. Verify `(asset_id & MASK_TYPE) == TYPE_FOREIGN` → ensures 0xF... namespace
2. Check `!ForeignAssetMapping::contains_key(location)` → no duplicate Location
3. Check generated and manual IDs both satisfy the `0xF...` namespace contract
4. Reject collisions against both live `pallet-assets` identity and any retained reverse mapping, including a mapping whose ledger asset was later destroyed
5. Reject every host-reserved location before creating or changing either mapping direction

`Transactional publication and delegation`:

1. Store `ForeignAssetMapping[location] = asset_id`
2. Store `ForeignAssetLocationByAssetId[asset_id] = location`
3. Call `pallet_assets::force_create(asset_id, AssetOwner, ...)` via Root origin
4. Call `pallet_assets::force_set_metadata(...)` via Root origin
5. Invoke `TokenDomainHook::on_token_registered(Foreign(asset_id))`
6. Emit `ForeignAssetRegistered { asset_id, location, symbol }`

The [registration bodies](../src/lib.rs) publish both mappings before fallible ledger creation, metadata and hook calls. Their generated dispatch layer and explicit transaction restore storage on error; earlier map, ledger, encoding and callback work is still incurred. Linking skips creation/metadata but retains mapping-before-hook/event order. An arbitrary raw old reverse mapping is not authenticated merely by migrating its forward key.

Try-state proves the retained mapping is an exact live bijection: every Location owns one unique foreign-namespaced `AssetId`, no Location is host-reserved, every forward identity resolves to the same reverse Location, forward/reverse cardinalities match, and every mapped ID still exists in `pallet-assets`. Corruption tests separately falsify missing, mismatched, orphan, duplicate, non-foreign, reserved-location, and deleted-ledger identities. The registry does not own `pallet-assets` destruction: a host composition must prevent a mapped ledger from being destroyed while its mapping is retained, or define an explicit atomic retirement lifecycle that preserves bijectivity. Without that host policy, generic owner or force destruction can leave an orphaned mapping that try-state rejects.

The test host alone uses the workspace-patched Assets callback. `reverse_mapping_guards_destruction_without_blocking_unlinked_cleanup` checks one `ForeignAssetLocationByAssetId::contains_key` predicate against actual storage. Root, owner and direct destruction refuse a mapped class; an unlinked class of the same namespace and owner completes cleanup. The mock Weight is a sentinel, not a host price. Independent hosts must supply their own lifecycle enforcement; the registry does not install this callback.

The `runtime-benchmarks` extras `destruction_guard_present` and `destruction_guard_absent` isolate the negated reverse-key presence check. Both prepare two foreign classes with one retained eight-junction Location; the other mapping is removed only during fixture setup. Presence refuses, absence allows. Neither block runs a callback tuple, dispatches `start_destroy`, checks owner/holds/freezes, or writes status. These are predicate inputs, not whole-call weights or a bound on arbitrary trie geometry.

### Why Hybrid (Not Pure Hashing)?

`Problem with pure hashing`:

- XCM v4 → v5 migration changes Location SCALE encoding
- Same conceptual asset (e.g., `Parachain(2000)::PalletInstance(50)`) → different hash
- Breaks all existing balances and approvals

`Solution`:

- Hash only at registration time
- Store mapping in runtime storage
- XCM converter does O(1) storage lookup (not re-hashing)
- Migration: `migrate_location_key(old_loc, new_loc)` updates key, preserves AssetId

### Manual Registration (Edge Cases)

`register_foreign_asset_with_id(location, asset_id)`:

- For manual ID assignment (collision resolution, specific namespace requirements)
- Still validates 0xF... bitmask
- Use case: Governance override when hash collides with existing asset

`link_existing_asset(location, asset_id)`:

- Reads the existing `Assets::Asset` row once instead of testing key presence. Missing rows return `AssetNotFound`; `Destroying` returns Assets `IncorrectStatus` before either mapping, hook or event. Live and frozen classes remain eligible. `link_existing_asset_refuses_destruction_but_accepts_frozen_class` checks rollback, completion of unlinked destruction and reuse of the Location for a frozen class. The same key count does not establish unchanged decoding cost.
- Executes mapping, token-domain hook, and event atomically; hook rejection leaves both mapping directions unchanged
- Use case: Retroactive registration after manual asset creation
- Skips `force_create`, only stores mapping

## AssetKind Bitmask Classification

The runtime uses a 4-bit type prefix for O(1) asset kind inspection:

| Type | Bitmask | Example | Description |
| --- | --- | --- | --- |
| `Native` | `0x0000_0000` | `0x0000_0000` | Native chain token (single instance) |
| `Protocol` | `0x1XXX_XXXX` | `0x1000_0042` | Protocol/local assets (28-bit index) |
| `StakedLocal` | `0x5XXX_XXXX` | `0x5000_002A` | Native/local staking receipt assets |
| `StakedForeign` | `0x6XXX_XXXX` | `0x6000_002A` | Foreign staking receipt assets |
| `LP` | `0x7XXX_XXXX` | `0x7000_002A` | Liquidity pool tokens (28-bit index) |
| `Foreign` | `0xFXXX_XXXX` | `0xF123_4567` | XCM-bridged foreign assets (28-bit index) |

`Classification logic`:

```rust
pub fn is_foreign(asset_id: AssetId) -> bool {
    (asset_id & MASK_TYPE) == TYPE_FOREIGN
}
```

`Namespace capacity`:

- Each type: 2^28 = 268,435,456 unique assets
- Each production namespace has 2^28 = 268,435,456 possible indices under the current 4-bit type-prefix contract
- Foreign assets guaranteed non-overlapping with protocol/staked/LP local namespaces

## Core Components

### 1. Bidirectional Registry Storage

```rust
#[pallet::storage]
pub type ForeignAssetMapping<T: Config> = StorageMap<
    _,
    Blake2_128Concat,
    Location,
    AssetId,
    OptionQuery,
>;

#[pallet::storage]
pub type ForeignAssetLocationByAssetId<T: Config> = StorageMap<
    _,
    Blake2_128Concat,
    AssetId,
    Location,
    OptionQuery,
>;
```

`Access patterns`:

- `location_to_asset(location)` → O(1) lookup during XCM execution
- `asset_to_location(asset_id)` / `convert_back(asset_id)` → O(1) reverse lookup when the runtime needs inverse identity
- Bijectivity checks stay O(1) instead of scanning all registered foreign assets

### 2. AssetIdGenerator (xcm_config.rs)

```rust
pub struct Blake2AssetIdGenerator;

impl Convert<Location, AssetId> for Blake2AssetIdGenerator {
    fn convert(location: Location) -> AssetId {
        let hash = blake2_256(&location.encode());
        let raw_id = u32::from_le_bytes([hash[0], hash[1], hash[2], hash[3]]);
        TYPE_FOREIGN | (raw_id & MASK_INDEX)
    }
}
```

`Properties`:

- Deterministic: Same Location → Same ID (at time of registration)
- Uniform distribution: BLAKE2 ensures even spread across 28-bit space
- Collision rate: ~1 in 268M (negligible for typical parachain deployments)

### 3. LocationToAssetId Converter

XCM AssetTransactor uses this converter to resolve incoming assets:

```rust
impl Convert<Location, AssetId> for LocationToAssetIdConverter {
    fn convert(location: Location) -> AssetId {
        // O(1) storage lookup (NOT re-hashing)
        ForeignAssetMapping::<Runtime>::get(location)
            .unwrap_or(AssetId::MAX)  // Reject unregistered assets
    }
}
```

`Failure mode`: Unregistered assets return invalid ID → transfer rejected.

### 4. Governance Parameters

| Parameter | Type | Description |
| --- | --- | --- |
| `RegistryOrigin` | `EnsureOrigin` | Who can register assets (typically Root/Council) |
| `AssetOwner` | `AccountId` | Account that owns created assets (typically Treasury) |
| `AssetIdGenerator` | `Convert<Location, AssetId>` | Hashing strategy (BLAKE2 default) |
| `ReservedLocations` | `Contains<Location>` | Host-owned locations excluded from every foreign mapping transition |

## Asset Registry Read-Model Contract

This subsystem follows the project-wide [`read-model.contract.en.md`](../../../../docs/deos/read-model.contract.en.md) split.

### Canonical on-chain asset-registry projections

The current pallet already provides chain-native bounded reads for foreign-asset identity truth through:

- `location_to_asset(location)` as the authoritative `Location -> AssetId` mapping
- `asset_to_location(asset_id)` / `MaybeEquivalence::convert_back(asset_id)` as the bounded reverse projection
- the linked `pallet-assets` existence/metadata surface for a known `AssetId`
- governance-controlled registration and migration events/state transitions for known assets
- deterministic namespace validation (`0xF...`); downstream economic activation remains separate from registry identity in the current DEOS runtime

These are the authoritative bounded surfaces for live foreign-asset identity in both directions.

### Indexed / materialized asset-registry views

The pallet intentionally does **not** promise these as canonical on-chain surfaces:

- full registration history timelines
- migration history timelines
- broad catalog browsing/search across all registered foreign assets beyond the bounded reverse projection
- operator-facing onboarding dashboards and ecosystem directories

Those belong to events plus external indexing/materialization rather than extra permanent registry storage.

### Current boundary for asset discovery

The current boundary is intentionally bounded, not asymmetric:

- known `Location -> AssetId` resolution is chain-native
- known `AssetId -> Location` resolution is chain-native
- known `AssetId -> metadata` resolution is chain-native through `pallet-assets`
- broad catalog discovery/search across many assets is still an indexed/materialized concern

## Ecosystem Integration

### Connection to XCM (Primary Inflow)

When an XCM message transfers foreign assets:

1. XCM executor calls `AssetTransactor::transfer_asset(asset, location, ...)`
2. AssetTransactor converts `asset.id` (Location) → `AssetId` via storage lookup
3. If registered → standard `pallet-assets` transfer
4. If unregistered → reject transfer (asset not whitelisted)

`Implicit whitelist`: Only governance-registered assets can enter the runtime.

### Connection to DEOS Router (Foreign Swaps)

Router accepts foreign assets in swap paths if:

1. Asset is registered (has valid AssetId)
2. Liquidity pool exists for the pair

Example: `swap(USDC_Foreign, Native)` where `USDC_Foreign = 0xF123_4567` (registered).

### Connection to Burn Actor (Fee Compression)

The Burn Actor processes foreign assets via:

1. Check if asset is in `BurnableAssets` registry
2. If `asset.is_foreign()` → swap to Native
3. Burn Native through the configured Burn Actor Step

Foreign assets must be registered before the Burn Actor can process them.

### Connection to Liquidity-Provisioning Actors (Foreign LP Pairs)

Liquidity-provisioning actors can create liquidity pools with foreign assets:

- Example: `Native <-> USDC_Foreign` pool
- Both assets must exist in `pallet-assets`
- Foreign asset must be registered via Asset Registry first

## Events

| Event | Description |
| --- | --- |
| `ForeignAssetRegistered { asset_id, location, symbol }` | New foreign asset registered or linked |
| `MigrationApplied { asset_id, old_location, new_location }` | Location key migrated (XCM version upgrade) |

## Migration Pattern (XCM Version Upgrades)

`Scenario`: XCM v4 → v5 changes Location encoding.

`Without migration`:

- Old Location key in storage → no longer matches incoming XCM messages
- All foreign asset transfers fail

`With `migrate_location_key``:

```rust
// Governance proposal
migrate_location_key(
    old_location: Location::V4(ParachainLocation),
    new_location: Location::V5(ParachainLocation),
)
```

`Result`:

1. Remove `ForeignAssetMapping[old_location]`
2. Insert `ForeignAssetMapping[new_location] = asset_id`
3. Keep `ForeignAssetLocationByAssetId[asset_id] = new_location` in sync
4. AssetId unchanged → all balances, approvals, pools preserved
5. Emit `MigrationApplied` event

## Implementation Status

- `Mechanism`: Governance-triggered registration (no user extrinsics).
- `Strategy`: Hybrid (deterministic generation + persistent storage).
- `Security`: RegistryOrigin, generated/manual bitmask validation, live-ledger plus retained-reverse collision checks, and transactional hook composition.
- `Migration Path`: `migrate_location_key` for XCM upgrades.
- `Integration`: Full support in Router, Burn Actor, and liquidity-provisioning actors via `pallet-assets`.
- `Domain Bootstrap Hook`: Host-supplied composition runs after mapping/ledger publication; no economic bootstrap is built into the registry.
