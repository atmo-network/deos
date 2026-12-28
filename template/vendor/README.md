# Vendored packages

This directory holds published crates.io packages with narrow local corrections. DEOS does not fork a package for features or convenience. A package lands here only when the selected Polkadot SDK line or one of its dependents pins a version that upstream will not fix, and the fix cannot reach DEOS through a compatible lock update.

Every package keeps its published name and version, so dependents and `Cargo.lock` still see the original identity. Cargo `[patch.crates-io]` swaps in the local source. Each package directory carries its own note with the source archive identity, the exact change, the advisory or defect it closes, its validation and its limits. This index is the map. The notes stay authoritative for detail.

## Who patches what

The table covers two independent Cargo workspaces: the runtime workspace (`template/Cargo.toml`) and the isolated PVF validation host (`template/tools/pvf-validation/Cargo.toml`). Each lists its own `[patch.crates-io]` entries. The separately staged 2612 relay body executor (`template/tools/deos-bounded-dmp/wasm-call-2612.toml`, full checkout only) also patches `crypto-bigint` 0.5.5 for `elliptic-curve` via `k256`; it does not inherit the runtime patch table.

| Package | Runtime workspace | PVF host | Pulled in by | Note |
| --- | :---: | :---: | --- | --- |
| `pallet-assets` 56.0.0 | ✓ | — | `parachains-common` / SDK umbrella → runtime | [`DEOS-BACKPORT.md`](pallet-assets/DEOS-BACKPORT.md) |
| `cumulus-pallet-xcmp-queue` 0.37.0 | ✓ | — | SDK umbrella → runtime inbound XCMP handler | [`DEOS-CORRECTION.md`](cumulus-pallet-xcmp-queue/DEOS-CORRECTION.md) |
| `crypto-bigint` 0.5.5 | ✓ | ✓ | `elliptic-curve` 0.13 → `k256` / `ecdsa` (and `p256` in the host) | [`SECURITY-BACKPORT.md`](crypto-bigint/SECURITY-BACKPORT.md) |
| `hickory-proto` 0.24.4 | lock only | ✓ | `libp2p-mdns` directly; `libp2p-dns` via `hickory-resolver` 0.24 | [`SECURITY-BACKPORT.md`](hickory-proto/SECURITY-BACKPORT.md) |
| `webpki-roots` 0.25.4 | lock only | ✓ | `libp2p-websocket` → `sc-network`, `sc-telemetry` | [`SECURITY-BACKPORT.md`](webpki-roots/SECURITY-BACKPORT.md) |
| `hickory-proto` 0.26.2 (`hickory-proto-026/`) | — | — | Retained for the 2609 corrected-node build; the host's 2612 graph selects upstream 0.26.4 | [`SECURITY-BACKPORT.md`](hickory-proto-026/SECURITY-BACKPORT.md) |
| `lru` 0.7.8 (`lru-0.7.8/`) | — | ✓ | `tracing-log` → `sc-tracing` → PVF workers | [`SECURITY-BACKPORT.md`](lru-0.7.8/SECURITY-BACKPORT.md) |
| `lru` 0.12.3 (`lru-0.12.3/`) | — | ✓ | `libp2p-identify` → `sc-network` | [`SECURITY-BACKPORT.md`](lru-0.12.3/SECURITY-BACKPORT.md) |
| `memmap2` 0.5.10 (`memmap2-0.5.10/`) | — | ✓ | `parity-db` → `sc-client-db` | [`SECURITY-BACKPORT.md`](memmap2-0.5.10/SECURITY-BACKPORT.md) |
| `str0m-openssl` 0.6.0 | — | — | Retained for the 2609 corrected-node build; the 2612 host uses shared 0.7.0 | [`SECURITY-BACKPORT.md`](str0m-openssl/SECURITY-BACKPORT.md) |
| `str0m-openssl` 0.7.0 (`str0m-openssl-0.7.0/`) | — | ✓ | `str0m` → `litep2p` → `sc-network` on the 2612 host graph | [`SECURITY-BACKPORT.md`](str0m-openssl-0.7.0/SECURITY-BACKPORT.md) |

"Lock only" means the runtime workspace resolves the patched source in `Cargo.lock` and metadata, but the all-feature, all-target workspace tree with normal and build edges does not select it. This says nothing about dev dependencies, standalone tests, explicit parent checks or the separate host. In the runtime lock, `libp2p-mdns` 0.46.0 uses Proto directly, `libp2p-dns` 0.42.0 uses Resolver 0.24.4, and `libp2p-websocket` 0.44.0 uses WebPKI Roots 0.25.4.

Cargo Audit omits these local path packages. Check their backports against the source identities in the linked notes, not the absence of a registry finding. The [Hickory note](hickory-proto/SECURITY-BACKPORT.md) describes two wire fixes, not fixes for text parsing or DNSSEC. The runtime workspace's resolved Proto 0.24.4 features exclude both `text-parsing` and `dnssec`; Resolver 0.24.4 also lacks `dnssec`. Requesting validation in that resolver configuration does not provide DNSSEC validation.

The host's `polkadot-stable2612` graph selects published `str0m-openssl` 0.7.0, so it patches the shared [`template/vendor/str0m-openssl-0.7.0`](str0m-openssl-0.7.0/SECURITY-BACKPORT.md) copy and retains the DTLS read-count correction. Its former `tracing-subscriber` 0.3.19 backport is not patched or selected on that graph, which resolves registry `tracing-subscriber` 0.3.20; the retired `tools/pvf-validation/vendor/tracing-subscriber-0.3.19` directory is historical 2609 host source preserved at commit `07cc26de` and is not patched or selected by any current workspace.

## What each correction is for

- **SDK behavior corrections.** These packages are used only by the runtime workspace.
  - `pallet-assets`: `transfer_all`, fungible transfers and `resolve_credit_with` credit already-issued units without demanding fresh issuance capacity, zero mint or burn still requires the issuer or admin, and direct `fungibles::Destroy` with a zero maximum removes no rows. The pre-destruction callback declares its additional Weight. The ordinary runtime selects [ForeignDestructionGuard](../runtime/src/configs/assets_config.rs), refusing every foreign class by ID without a registry read. The selected 56.0.0 still needs these corrections.
  - `cumulus-pallet-xcmp-queue`: [The local patch](cumulus-pallet-xcmp-queue/DEOS-CORRECTION.md) makes both settlements fallible, skips empty enqueues and leaves unaffordable XCM and signal pages uncounted. The inbound page storage removal predates 2612. Both settlement failures still reproduce on 0.37.0. See the [integration limits](../../docs/deos/actors.integration.en.md#installed-xcmp-allowance-and-custody-loss) before inferring progress.
  - `sp-api-proc-macro` is retired: `stable2612` ships the transaction-depth write-back (`#13439`) and the macro resolves only as a transitive dependency.
- **Security backports to old version lines.** Dependents pin these lines, so the published fixed versions are unreachable.
  - `crypto-bigint`: RUSTSEC-2026-0387.
  - `hickory-proto` 0.24: RUSTSEC-2026-0119 and RUSTSEC-2026-0491.
  - `hickory-proto` 0.26: RUSTSEC-2026-0491.
  - `webpki-roots`: RUSTSEC-2026-0381, removing a distrusted root.
  - `lru` 0.7.8: RUSTSEC-2026-0253.
  - `lru` 0.12.3: RUSTSEC-2026-0253 and RUSTSEC-2026-0002.
  - `memmap2`: RUSTSEC-2026-0186.
  - `str0m-openssl` 0.6.0 / 0.7.0: corrects the length reported by its DTLS read.

Several notes describe themselves as local compatibility backport proposals: the official advisory range still marks the version affected. Release-assurance records whether each finding is fixed by source, absent from a role's build graph, or excluded by caller analysis. Its exception ledgers own that decision, not this index.

The `str0m-openssl` 0.6.0 note says that there is "no root Cargo patch … or consumer selection". That describes the runtime workspace: the PVF host patches the shared 0.7.0 copy, while the 2609 corrected-node build uses 0.6.0.

## Maintenance rules

- Change a package only together with its note, and keep the published version number.
- Review every package change against affected source proofs. Package inventories include local notes, so even prose edits can invalidate a binding. This index sits outside the package directories.
- Retire a package when a compatible upstream release carries the fix. Remove it from every `[patch.crates-io]` table that lists it, delete the directory, and update this table.
- Verify a consumer chain with `cargo tree --locked --offline -i <name>@<version> -e normal,build`, run from the owning workspace.
