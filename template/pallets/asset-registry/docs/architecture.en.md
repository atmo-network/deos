# Asset Registry Architecture

The [pallet](../src/lib.rs) associates a current XCM `Location` with a foreign class in `pallet-assets`. It owns the two identity maps, not reserve trust, delivery, fee selection or economic activation. Having a foreign class does not imply registration. A registered class need not have issuance, a pool or a curve.

## Registration and lookup

| Operation | Source of identity | Ledger action |
| --- | --- | --- |
| `register_foreign_asset` | Host `AssetIdGenerator::convert(location)`, once | Create and set metadata |
| `register_foreign_asset_with_id` | Explicit ID under the same collision checks | Create and set metadata |
| `link_existing_asset` | Existing live or frozen class | Read status and symbol; no built-in ledger mutation |
| `migrate_location_key` | Stored ID at the old location | No class change |

All four calls require the host’s `RegistryOrigin`. The two creation paths call Assets with Root, so the host must admit Root through Assets’ `ForceOrigin`. Neither the class owner nor a particular generator is fixed by the package.

### Genesis registration

`GenesisConfig::registrations` defaults to an empty list. Each entry supplies the location, metadata, minimum and sufficiency to `register_foreign_asset` in order. With nonempty input both `RegistryOrigin` and Assets’ `ForceOrigin` must accept Root. The host must place existing Assets classes before the registry and make any hook prerequisites available at that point. Genesis does not grant a new dispatch origin or install an ongoing onboarding mechanism.

Failure aborts construction; discard the entire failed build, not just its last entry. Verify the resulting maps and classes rather than expecting block-zero events. `genesis_uses_the_host_generator_and_rejects_invalid_registrations` exercises the mock host’s successful creation, reserved and duplicate keys, invalid namespace, derived collision, oversize symbol, zero minimum and rejecting hook.

### Registration Flow

Automatic creation uses the host’s generator only after checking metadata length, the host’s reserved locations and forward-key availability. The [mock generator](../src/mock.rs) uses a sibling parachain index, not a required hash algorithm. A generated ID outside the foreign namespace fails; see `generated_registration_rejects_non_foreign_namespace` in the [tests](../src/tests.rs).

Both creation paths require:

1. Name and symbol each fit the Assets `StringLimit`.
2. The location is not in `ReservedLocations` and has no forward entry.
3. The ID satisfies `(asset_id & MASK_TYPE) == TYPE_FOREIGN`.
4. Neither the ledger nor the reverse map already contains the ID. A retained reverse key is sufficient to block reuse even after ledger deletion.
5. The minimum is nonzero and Assets accepts creation. `is_sufficient` governs account existence, not acceptance as a fee currency.

`Transactional publication and delegation`:

1. Store `ForeignAssetMapping[location] = asset_id`
2. Store `ForeignAssetLocationByAssetId[asset_id] = location`
3. Call `pallet_assets::force_create` with `AssetOwner::get()`, sufficiency and minimum via Root
4. Call `pallet_assets::force_set_metadata(...)` via Root origin
5. Invoke `TokenDomainHook::on_token_registered(Foreign(asset_id))`
6. Emit `ForeignAssetRegistered { asset_id, location, symbol }`

The [registration bodies](../src/lib.rs) publish both mappings before fallible ledger creation, metadata and hook calls. Their generated dispatch layer and explicit transaction restore storage on error; earlier map, ledger, encoding and callback work is still incurred. Linking skips class creation and metadata writes, but reads the symbol after the hook for the registration event. An arbitrary raw old reverse mapping is not authenticated merely by migrating its forward key.

`try_state_reconciles_exact_foreign_asset_bijection_and_ledger_identity` exercises the full `try-runtime` audit. The audit scans forward entries, checks namespace, reservations, distinct IDs, ledger existence and exact inverse, then counts reverse keys to catch orphans. This is not a hot-path scan or a test of live status: a destroying class still has a ledger row. A host must prevent destruction under a retained mapping or supply an authorized atomic retirement lifecycle.

### Destruction diagnostics

The test host uses the workspace-patched Assets callback. `reverse_mapping_guards_destruction_without_blocking_unlinked_cleanup` checks one `ForeignAssetLocationByAssetId::contains_key` predicate against actual storage. Root, owner and direct destruction refuse a mapped class; an unlinked class of the same namespace and owner completes cleanup. The mock Weight is a sentinel, not a host price. Independent hosts must supply their own lifecycle enforcement; the registry does not install this callback.

The `runtime-benchmarks` extras `destruction_guard_present` and `destruction_guard_absent` isolate the negated reverse-key presence check. Both prepare two foreign classes with one retained eight-junction Location; the other mapping is removed only during fixture setup. Presence refuses, absence allows. Neither block runs a callback tuple, dispatches `start_destroy`, checks owner/holds/freezes, or writes status. These are predicate inputs, not whole-call weights or a bound on arbitrary trie geometry.

Four further [extras](../src/benchmarking.rs) use the same zero-supply pair. `start_destroy_owner_success` and `start_destroy_root_success` dispatch Assets `start_destroy` on the unlinked class and check `Destroying` and one new `DestructionStarted` event. Their `_refusal` counterparts require `CallbackFailed`, a live class, unchanged event count and matching forward and reverse entries. These are pallet calls via FRAME’s unfiltered dispatch with prepared origins, not signed extrinsics, direct trait calls, cleanup or final deletion.

A benchmark host can bind `BenchmarkDestructionGuard<T, Policy>` as its Assets callback. It delegates the destruction predicate and surcharge to `Policy` (default unit) except in a fresh FRAME dispatch context marked privately by the diagnostics. Other lifecycle methods retain the trait defaults. Setup checks the configured predicate on both classes before recording, even without optional verification. The recorded body includes the diagnostic context and dispatch, not the setup checks. The adapter rejects an ambient context rather than marking it; its scoped `Weight::MAX` is a sentinel, never a tariff. Other hosts need an equivalent callback to exercise these extras. No runtime storage or production binding is supplied by the adapter.

The regular `link_existing_asset` benchmark and the `link_destroying_asset_refusal` extra prepare an unlinked class directly in Assets, with name and symbol each at the host’s `StringLimit`. Both decode and dispatch the Root link call at maximum encoded Location width. Success verifies both mappings and the exact registration event. The extra starts destruction under the scoped diagnostic policy before recording and verifies `IncorrectStatus`, unchanged event count, no mappings and retained `Destroying` status. This checks linking after destruction starts, not destruction of a linked class.

### Why retain the mapping?

Deriving the ID from every incoming `Location` would make identity depend on the current routing key and its encoding. Instead, automatic registration derives the ID once, and conversion looks up the retained mapping. [Location remapping](#location-remapping) changes that association without reassigning the ledger class.

### Manual Registration (Edge Cases)

`register_foreign_asset_with_id` takes an explicit ID alongside location, metadata, minimum and sufficiency. It can select a free foreign ID after a generator collision; it cannot overwrite a class or a retained reverse entry. See `register_collision_fails` and `registration_rejects_retained_reverse_identity_after_ledger_removal`.

`link_existing_asset`:

- Reads the existing `Assets::Asset` row once instead of testing key presence. Missing rows return `AssetNotFound`; `Destroying` returns Assets `IncorrectStatus` before either mapping, hook or event. Live and frozen classes remain eligible. `link_existing_asset_refuses_destruction_but_accepts_frozen_class` checks rollback, completion of unlinked destruction and reuse of the Location for a frozen class. The same key count does not establish unchanged decoding cost.
- Reads the existing symbol for the registration event; see `link_existing_asset_emits_symbol` and `failed_link_hook_rolls_back_both_identity_directions`.

## AssetKind Bitmask Classification

The [shared primitives](../../../primitives/src/assets.rs) distinguish the Native ledger from every Assets key, including local ID zero. Protocol, local staking receipts, foreign staking receipts and LP classes have separate prefixes. A foreign ID uses the high nibble `0xF` and a 28-bit index. Even `u32::MAX` satisfies this mask: absence cannot be encoded as that ID. A namespace check is not a membership lookup.

`AssetKind::Local(id)` and `AssetKind::Foreign(id)` name the same physical ledger for the same number. Only one is canonical; see `local_and_foreign_same_id_share_ledger_identity` and `canonical_asset_representation_is_unique`.

## Core Components

Both [storage maps](../src/lib.rs) use `Blake2_128Concat` and `OptionQuery`. The storage hasher is independent of the configured ID generator.

| Storage | Getter | Conversion on `Pallet<T>` |
| --- | --- | --- |
| `ForeignAssetMapping` | `location_to_asset` | `Convert<Location, Option<T::AssetId>>` or `MaybeEquivalence::convert` |
| `ForeignAssetLocationByAssetId` | `asset_to_location` | `MaybeEquivalence::convert_back` |

Each conversion looks up one key and returns `None` if absent. There is no sentinel, fallback derivation or ledger validation during conversion. `register_lookup_isomorphism` compares both getters with the trait results after explicit registration. A host transactor decides how a miss affects execution.

The host binds `RegistryOrigin`, `AllowLocationMigration`, `AssetOwner`, `AssetIdGenerator`, `ReservedLocations`, `TokenDomainHook` and `WeightInfo`. A hook may commit additional state or reject the operation. The unit hook does nothing; remapping invokes no registration hook.

## Asset Registry Read-Model Contract

The [read-model contract](../../../../docs/deos/read-model.contract.en.md) distinguishes bounded on-chain reads from materialized history. Current forward and reverse entries, a known class and its Assets metadata are chain-native. A consumer that needs class status must read it separately. The two maps do not expose old routes, custody, or settlement.

Registration and migration events are chain outputs. Full timelines, cross-asset catalog search and onboarding dashboards require materialization; there is no corresponding bounded registry query.

## Events

| Event | Description |
| --- | --- |
| `ForeignAssetRegistered { asset_id, location, symbol }` | New foreign asset registered or linked |
| `MigrationApplied { asset_id, old_location, new_location }` | Location key changed for the same asset ID |

## Location Remapping

`src/lib.rs::migrate_location_key` takes two `staging_xcm::latest::Location` values, not version-tagged locations. After `RegistryOrigin`, a false `AllowLocationMigration` returns `BadOrigin` before mapping access. This storage-free switch leaves registration and linking unchanged. Enabled migration requires an existing source and a free, non-reserved destination. It removes the old forward key, writes the new forward and reverse entries for the same ID and emits `MigrationApplied`. It does not convert an incompatible storage encoding.

The call neither rewrites balances and approvals nor translates messages or claim records keyed by the old location. A host that needs continuity for outstanding obligations cannot infer it from unchanged ledger identity.
