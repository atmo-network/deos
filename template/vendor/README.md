# Vendored packages

This directory holds published crates.io packages with narrow local corrections. DEOS does not fork a package for features or convenience. A package lands here only when the selected Polkadot SDK line or one of its dependents pins a version that upstream will not fix, and the fix cannot reach DEOS through a compatible lock update.

Every package keeps its published name and version, so dependents and `Cargo.lock` still see the original identity. Cargo `[patch.crates-io]` swaps in the local source. Each package directory carries its own note with the source archive identity, the exact change, the advisory or defect it closes, its validation and its limits. This index is the map. The notes stay authoritative for detail.

## Who patches what

The table covers two independent Cargo workspaces: the runtime workspace (`template/Cargo.toml`) and the isolated PVF validation host (`template/tools/pvf-validation/Cargo.toml`). Each lists its own `[patch.crates-io]` entries. The separately staged 2611 relay body executor (`template/tools/deos-bounded-dmp/wasm-call-2611.toml`, full checkout only) also patches `crypto-bigint` 0.5.5 for `elliptic-curve` via `k256`; it does not inherit the runtime patch table.

| Package | Runtime workspace | PVF host | Pulled in by | Note |
| --- | :---: | :---: | --- | --- |
| `pallet-assets` 55.0.0 | ✓ | — | `parachains-common` / SDK umbrella → runtime | [`DEOS-BACKPORT.md`](pallet-assets/DEOS-BACKPORT.md) |
| `cumulus-pallet-xcmp-queue` 0.36.0 | ✓ | — | `cumulus-pallet-parachain-system` → runtime inbound XCMP | [`DEOS-CORRECTION.md`](cumulus-pallet-xcmp-queue/DEOS-CORRECTION.md) |
| `crypto-bigint` 0.5.5 | ✓ | ✓ | `elliptic-curve` 0.13 → `k256` / `ecdsa` (and `p256` in the host) | [`SECURITY-BACKPORT.md`](crypto-bigint/SECURITY-BACKPORT.md) |
| `hickory-proto` 0.24.4 | lock only | ✓ | `hickory-resolver` 0.24 → `libp2p-dns`, `libp2p-mdns` | [`SECURITY-BACKPORT.md`](hickory-proto/SECURITY-BACKPORT.md) |
| `webpki-roots` 0.25.4 | lock only | ✓ | `libp2p-websocket` → `sc-network`, `sc-telemetry` | [`SECURITY-BACKPORT.md`](webpki-roots/SECURITY-BACKPORT.md) |
| `hickory-proto` 0.26.2 (`hickory-proto-026/`) | — | — | Retained for the 2609 corrected-node build; the host's 2611 graph selects upstream 0.26.4 | [`SECURITY-BACKPORT.md`](hickory-proto-026/SECURITY-BACKPORT.md) |
| `lru` 0.7.8 (`lru-0.7.8/`) | — | ✓ | `tracing-log` → `sc-tracing` → PVF workers | [`SECURITY-BACKPORT.md`](lru-0.7.8/SECURITY-BACKPORT.md) |
| `lru` 0.12.3 (`lru-0.12.3/`) | — | ✓ | `libp2p-identify` → `sc-network` | [`SECURITY-BACKPORT.md`](lru-0.12.3/SECURITY-BACKPORT.md) |
| `memmap2` 0.5.10 (`memmap2-0.5.10/`) | — | ✓ | `parity-db` → `sc-client-db` | [`SECURITY-BACKPORT.md`](memmap2-0.5.10/SECURITY-BACKPORT.md) |
| `str0m-openssl` 0.6.0 | — | — | Retained for the 2609 corrected-node build; the 2611 host uses shared 0.7.0 | [`SECURITY-BACKPORT.md`](str0m-openssl/SECURITY-BACKPORT.md) |
| `str0m-openssl` 0.7.0 (`str0m-openssl-0.7.0/`) | — | ✓ | `str0m` → `litep2p` → `sc-network` on the 2611 host graph | [`SECURITY-BACKPORT.md`](str0m-openssl-0.7.0/SECURITY-BACKPORT.md) |

"Lock only" means the package appears in the runtime `Cargo.lock` but in no runtime-workspace build graph for any target. The patch keeps that lock entry on the corrected source, so audits of the lock see the fixed package.

The host's `polkadot-stable2611` graph selects published `str0m-openssl` 0.7.0, so it patches the shared [`template/vendor/str0m-openssl-0.7.0`](str0m-openssl-0.7.0/SECURITY-BACKPORT.md) copy and retains the DTLS read-count correction. Its former `tracing-subscriber` 0.3.19 backport is not patched or selected on that graph, which resolves registry `tracing-subscriber` 0.3.20; the retired `tools/pvf-validation/vendor/tracing-subscriber-0.3.19` directory is historical 2609 host source preserved at commit `07cc26de` and is not patched or selected by any current workspace.

## What each correction is for

- **SDK behavior corrections.** These packages are used only by the runtime workspace.
  - `pallet-assets`: `transfer_all` and fungible transfers credit already-issued units without demanding fresh issuance capacity, zero mint or burn still requires the issuer or admin, and direct `fungibles::Destroy` with a zero maximum removes no rows. The pre-destruction callback carries an explicit additional Weight; the reference runtime still selects unit. Re-vendored at 55.0.0 for the `polkadot-stable2611` line.
  - `sp-api-proc-macro` is retired: `stable2611` ships the transaction-depth write-back (`#13439`) and the macro resolves only as a transitive dependency. `cumulus-pallet-xcmp-queue 0.36.0` is re-vendored for the `polkadot-stable2611` line with two fallible-settlement corrections — the byte-scaled decoder extra in `take_first_concatenated_xcm` and the enqueue base reached when no batch fits — plus a guard that does not invoke the queue for a zero-message selection; otherwise an unaffordable page or batch over-reports or publishes a page-less ready book. The retired inbound page storage no longer exists. Retire each site only when the selected upstream settles it fallibly and avoids the empty-book publication, or supplies a justified different refusal shape, re-deriving the guard witnesses first. The one remaining inbound question, a conservative refusal when the affordable budget cannot cover the complete concatenated suffix, belongs to the [M3 inbound card](https://github.com/atmo-network/deos/blob/main/BACKLOG.md#enabled-runtime-correctness).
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
- Release-assurance pins the complete file inventory of every package directory here, notes included. Any edit inside a package directory, even to prose, therefore needs re-review of the affected source proofs. This index sits outside the package directories for that reason.
- Retire a package when a compatible upstream release carries the fix. Remove it from every `[patch.crates-io]` table that lists it, delete the directory, and update this table.
- Verify a consumer chain with `cargo tree --locked --offline -i <name>@<version> -e normal,build`, run from the owning workspace.
