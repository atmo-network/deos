# Builder19 Linux source-role map

Join the [archive finding index](builder19-original-rows.tsv) by package and archive version. Each original row for that coordinate has the listed result at maintained construction basis `949af0e8…` and historical RustSec `4ef2df8e…`. “Current versions” lists **all** selected versions of that package name, not a claim that one dependency edge replaced another.

| Package | Archive version | Current versions | Coordinate result | Original rows |
| --- | --- | --- | --- | ---: |
| anyhow | 1.0.98 | 1.0.103 | Version changed | 1 |
| crossbeam-epoch | 0.9.15 | 0.9.20 | Version changed | 1 |
| crypto-bigint | 0.5.2 | 0.5.2 | Same alert | 1 |
| h2 | 0.4.5 | 0.4.16 | Version changed | 1 |
| hickory-proto | 0.24.1 | 0.24.4 (local), 0.25.2 | Local source | 11 |
| hickory-proto | 0.25.2 | 0.24.4 (local), 0.25.2 | Same alert | 13 |
| hickory-resolver | 0.24.2 | 0.24.2, 0.25.2 | Same alert | 1 |
| hickory-resolver | 0.25.2 | 0.24.2, 0.25.2 | Same alert | 1 |
| idna | 0.4.0 | 1.0.3 | Version changed | 1 |
| keccak | 0.1.4 | 0.1.4 | Same alert | 1 |
| lru | 0.12.3 | 0.12.3 (local) | Local source | 2 |
| memmap2 | 0.9.3 | 0.9.11 | Version changed | 1 |
| rand | 0.8.5 | 0.8.5, 0.9.0 | Same alert | 1 |
| rand | 0.9.0 | 0.8.5, 0.9.0 | Same alert | 1 |
| rustix | 1.0.8 | 0.37.23, 0.38.42, 1.1.6 | Version changed | 1 |
| rustls | 0.23.31 | 0.23.46 | Version changed | 4 |
| rustls-webpki | 0.103.4 | 0.103.16 | Version changed | 5 |
| tokio | 1.45.0 | 1.53.3 | Version changed | 1 |
| tracing-subscriber | 0.3.19 | 0.3.20 | Version changed | 1 |
| wasmtime | 36.0.7 | 36.0.20 | Version changed | 8 |
| webpki-roots | 0.25.2 | 0.25.4 (local) | Local source | 1 |
| zstd | 0.13.3 | 0.12.4, 0.13.4 | Version changed | 1 |
| zstd-safe | 6.0.6 | 6.0.6, 7.4.0 | Same alert | 9 |
| zstd-safe | 7.2.4 | 6.0.6, 7.4.0 | Version changed | 12 |
| zstd-sys | 2.0.15+zstd.1.5.7 | 2.1.2+zstd.1.5.7 | Version changed | 1 |

## What the join proves

- **Same alert (28):** the maintained audit reports the same advisory ID on the exact selected registry package name/version/source. Reachability and the guarded caller's disposition remain to be reviewed.
- **Version changed (39):** the old registry coordinate is not selected. Each original alert has a selected version explicitly within its advisory’s patched range. That does not clear other selected versions of the same package; see the sibling results below.
- **Local source (14):** the old registry coordinate is absent and a path package is selected on that line. The local-source checks below distinguish backports, absent features and the published base correction. None transfers to a registry sibling.
- Of 44 maintained lockfile findings (vulnerability or unsound), 28 matched selected package identities; all 28 were already indexed. The other 16 are outside this Linux normal/build selection: quinn-proto 0.11.14 (7), rustls-webpki 0.101.4 (4), and one each for ring 0.16.20, h2 0.3.26, event-listener 5.3.1, libp2p-quic 0.11.1 and quinn-udp 0.5.4. This is not a current advisory refresh, an all-target exclusion, or evidence that Cargo compiled a binary.

## Primary range check for changed registry versions

At the pinned RustSec revision, read `crates/<package>/<advisory>.md` for each of the 39 original changed-version rows. Check the TOML advisory ID, package and non-withdrawal, and match the actual selected versions against `versions.patched` and `versions.unaffected` with Rust `semver 1.0.28` (including the build metadata on zstd-sys). As a positive control every original version fell outside both lists and was present in the original audit. Comparing **every** selected sibling produced 54 checks: 39 patched, six explicitly unaffected, nine still in range. The 54 outcomes matched membership in the maintained audit by advisory ID and exact registry package coordinate.

| Sibling checked in addition to the patched version | Range result at the historical DB |
| --- | --- |
| `zstd 0.12.4` | Explicitly unaffected for RUSTSEC-2026-0391. |
| `rustix 0.37.23`, `0.38.42` | Both explicitly unaffected for RUSTSEC-2026-0486. |
| `zstd-safe 6.0.6` | Of the twelve original 7.2.4 alerts, 0396, 0398 and 0405 are explicitly unaffected; 0395, 0397, 0399–0404 and 0406 remain in range (all RUSTSEC-2026). These nine are already in the 28 same-alert rows, not new findings. |

For a byte-level reproduction, iterate the original TSV in file order, restrict to `Version changed`, and emit one tab-separated line per current version in table order: advisory ID, package, archive version, current version, and `patched`, `unaffected` or `in-range` (neither safe range). The 54 LF-terminated lines without a header hash to SHA-256 `294dd97bea1621a78795044c7660ab0295f9dc7400ede94f11a3895c7bb285ae`. This is a version-range result only; it confers no source/API, binary or caller approval.

## Local-source check for the 14 substitutions

All three path package digests in construction basis `949af0e8…` matched both the staged sources and the checkout, using the producer’s package tree projection (skip only package-root `target` and `.git`). Against the pinned crates.io bases named in the package notes, changed `src/` files were confined to Hickory's encoder, name and message readers; LRU's library; and the roots library. Offline locked Linux normal/build `cargo tree --prefix none --format '{p}|{f}'` produced SHA-256 `ae3ffe7370368e17452a773db3a0689053c0971f3f9a0f6e271e4560ade8ab89` and confirmed the selected features in the table. These are source-level dispositions for the 14 indexed rows at the historical DB, not compilation, runtime tests or independent approval.

| Local base / features | RustSec rows | Evidence for this source role |
| --- | --- | --- |
| [Hickory 0.24.4](../../../../template/vendor/hickory-proto/SECURITY-BACKPORT.md); `mdns,socket2,tokio,tokio-runtime` | 2025-0006 | The base satisfies the advisory's patched 0.24 range; the vendor delta does not change the DNSSEC verifier source. |
| Same | 2026-0119, 0491 | Source backports: the encoder and name emitter cap stored candidates at 64 and compression attempts at 120; both readers limit initial allocation to eight and full message decoding delegates to the question reader. These are local changes, not claims that published 0.24.4 was fixed. |
| Same | 2026-0487, 0489, 0490 | The affected text parser is behind `text-parsing` in `src/serialize/mod.rs`; that feature is absent. This says nothing about a build enabling it or about the separate registry 0.25.2. |
| Same | 2026-0505, 0511, 0512, 0530, 0531 | DNSSEC validation is behind `dnssec` in `src/rr/mod.rs` and `src/xfer/mod.rs`; the selected features do not admit it. No DNSSEC repair is claimed. |
| [LRU 0.12.3](../../../../template/vendor/lru-0.12.3/SECURITY-BACKPORT.md); `default,hashbrown` | 2026-0002, 0253 | Both mutable iterator directions yield keys through shared references. In `pop`, detachment precedes reclamation and key drop. These source corrections do not rely on the caller never using the APIs. No new Miri or executable result. |
| [webpki-roots 0.25.4](../../../../template/vendor/webpki-roots/SECURITY-BACKPORT.md); no features | 2026-0381 | Direct comparison of ordered `TLS_SERVER_ROOTS` records to the published base found exactly the named emSign ECC Root CA - G3 removed, all other records identical (147 → 146). Applies only to this bundle, not other trust stores. |

**Rebinding local inputs to the combined fixed-host basis.** Both captures of `1eef1dbd…` used the same read-only proposed project. Each of the 197 local paths, file hashes and permission modes in their three package inventories matched that staged tree. Its complete relative path sets, bytes (Git blob IDs) and executable bits also matched Git at review revision `717d51a6`. For each base crate, both Cargo caches contained archives matching the SHA-256 in the committed package note; the packaged VCS identifier also matched the note. This checks the declared archive identity, not an independent upstream VCS checkout. Comparing all extracted base members to the staged package, including files outside `src/`, gave:

| Path package | Files: base → staged | Modified files | Added / omitted relative to base |
| --- | ---: | --- | --- |
| hickory-proto | 172 → 174 | Cargo.lock, Cargo.toml, src/op/message.rs, src/rr/domain/name.rs, src/serialize/binary/encoder.rs | Added SECURITY-BACKPORT.md and tests/security_wire.rs; none omitted. |
| lru | 9 → 8 | src/lib.rs | Added Cargo.lock, SECURITY-BACKPORT.md and tests/security_backport.rs; omitted .cargo_vcs_info.json, .github/workflows/main.yml, .gitignore and CHANGELOG.md. |
| webpki-roots | 15 → 15 | .gitignore, Cargo.toml, src/lib.rs | Added Cargo.lock and SECURITY-BACKPORT.md; omitted .github/dependabot.yml and .github/workflows/build.yml. |

The fixed basis selects all three exact path identities. Their platform metadata features match the sets in the historical table above. This establishes which files to review for the 14 historical substitutions and the separate December Hickory rows; it does not endorse their source-level dispositions, certify a registry sibling or prove what was compiled.

## Registry source check: zstd-safe 6.0.6

On the exact Linux normal/build graph, reverse selection from `zstd-safe@6.0.6` has just one direct parent (`zstd 0.12.4`), then `sp-maybe-compressed-blob 11.1.0` and `sc-executor-common 0.47.0`. The two wrappers 6.0.6 and 7.4.0 remain distinct Rust packages even though both select the same `zstd-sys 2.1.2+zstd.1.5.7`. The safe-6 and sys packages select only `std`; zstd 0.12.4 selects no features. The inspected reader, raw decoder, safe-6 implementation, native build script, SDK blob/executor and genesis caller files matched their respective source archive members. Classification below is specific to these nine 2026 advisory rows and this build basis.

| Rows | Source prerequisite | Scope of conclusion |
| --- | --- | --- |
| 0395, 0399, 0402, 0404 | The named stable-input compression parameter, deprecated prepared-dictionary initializers and both context-clone APIs in `zstd-safe/src/lib.rs` require `experimental`. | Feature absent. For 0395 it is the parameter variant, **not** the entire setter, that is absent. |
| 0401 | Dictionary training requires `zdict_builder`. | Feature absent; ordinary dictionary loading is distinct from training. |
| 0397, 0400 | The inspected stream reader wraps output at position zero, including at EOF. Its raw decoder creates its own context, streams and resets the session at a frame boundary; it does not switch that context to one-shot decompression. | Evidence for this reader only. Do not infer exclusion across all selected operations/generic callers or disqualify another consumer by a source grep. |
| 0403 | The stream decode API **is used** on prefixed code. Cargo does not select native legacy support. | Neither the output-size limit nor the fixture hash proves a native decoder property. Confirm the effective bundled C configuration, archive and linked producer separately. |
| 0406 | The traced path decodes; the condition concerns a multithreaded compression context. Cargo does not select `zstdmt`. | The blob crate also offers compression APIs. Keep whole-caller and native compiler/library/link coverage open. |

**0397/0400 — concrete source caller.** The three direct-parent edges above are unique on the locked target. In its production source, executor-common consumes the old blob helper through `RuntimeBlob::uncompress_if_needed`; the blob API returns bytes, not a decoder or context. Unprefixed input passes through. Prefixed input (including the saved guest) selects `stream::read::Decoder<BufReader<&[u8]>>` with an empty dictionary; the bounded `Read` delegates to `zio::Reader<_, raw::Decoder>`. The caller cannot supply a position or exchange that decoder's private context for the bulk API. Normal reads and EOF start at position zero; a subsequent frame resets only the session. The raw decoder's EOF method checks completion without one-shot decoding. Bulk APIs remain in the crate; their existence does not introduce a call edge on this route. This supports a finite source exclusion for these two rows, subject to independent review of the scope and concrete types, not an ELF-wide exclusion.

**0403/0406 — intended C build.** Decoding calls the native stream API. The old SDK helper also exports compression functions, but the reviewed executor-common call takes only the decode route. In `zstd-sys/build.rs` the inspected features and Script 02's `env -i` select bundled `cc`, not CMake or pkg-config; the preparation has no `ZSTD_SYS_USE_PKG_CONFIG` or C flag override. The normal non-thin, non-legacy branch adds neither the legacy source directory nor a legacy define: `zstd_decompress.c` defaults the macro to zero. Do not attribute the **thin-only** explicit zero define to this build. Without `zstdmt` the build helper does not define the native multithreading macro. Both Rust wrappers select this one sys package. These are checkable construction premises, not measurements of a linked library.

**Artifact gate.** Script 02's normal producer collects Cargo artifact/build-script messages and a separate ELF description; these do not by themselves attest the effective native compiler arguments, selected C objects in the static archive, or the linkage from that archive to this ELF. Before running an independently admitted build, settle how those inputs and outputs will be retained for 0403/0406. If the route changes reviewed construction inputs, recapture the basis and seek source review before compiling. Do not authorize compilation from a hash of the saved guest, import another tool's link proof, or require evidence from an as-yet unbuilt ELF as if it were already available. No Builder compilation or execution was used for these source checks.

## Registry source check: Hickory

At basis `949af0e8…`, the locked Linux normal/build reverse tree selects registry `hickory-proto 0.25.2` via `hickory-resolver 0.25.2 → litep2p 0.14.3`. Registry resolver 0.24.2 enters separately via `libp2p-dns 0.42.0 → libp2p 0.54.1` and uses the local protocol crate. These are dependency edges of the chain-spec tool, not evidence that creating a spec starts either network stack. The three registry archives match the construction basis; the inspected module gates, resolver constructors, wire entrypoints and Builder Create source matched the archive members. This check covers 15 registry rows, not the local-source substitutions.

| Registry package | 2026 advisory suffixes | Source conclusion for the selected features |
| --- | --- | --- |
| hickory-proto 0.25.2 | 0118, 0504, 0505, 0511, 0512, 0530, 0531, 0532 | `src/lib.rs` admits the validation module only with `dnssec-aws-lc-rs` or `dnssec-ring`; neither is in `futures-io,std,tokio`. The affected NSEC/NSEC3 and answer-validation paths are not selected. This does not exclude binary DNS record handling. |
| hickory-proto 0.25.2 | 0487, 0489, 0490 | `src/serialize/mod.rs` guards the zone lexer and text SVCB parameter parser under `text-parsing`, absent here. The binary SVCB record type is a different API. |
| hickory-resolver 0.24.2 and 0.25.2 (two rows) | 0514 | The older constructor in `async_resolver.rs` requires `dnssec` for the secure client; the newer one in `resolver.rs` requires `__dnssec`. Neither is selected. With validation requested, the no-feature arms warn and select the ordinary retry client. Excluding this advisory's validating path **does not** establish authenticated DNS. |
| hickory-proto 0.25.2 | 0119, 0491 | Binary name emission and message decoding exist in the selected source. The local 0.24.4 fixes do not alter this registry package. No source correction or complete caller exclusion has been demonstrated here. |

Script 04's fixed `create --raw-storage --verify named-preset` route reads the selected runtime, attaches the preset and calls `chain_spec.as_json(true)`; it does not explicitly start a DNS resolver in the inspected Builder branch. That fact alone does not bound downstream execution of the selected guest and host functions. A successful preset export alone would not exclude the two binary-wire rows. The scoped caller evidence below addresses their prerequisites without claiming a package repair.

## Registry source check: keccak, rand and crypto-bigint

The final four exact registry rows in the historical join have three absent feature/target prerequisites and one native backend decision requiring independent confirmation. The checks use the same locked Linux normal/build feature tree, the prepared target cfg and source files compared directly with their archive members. An in-range version remains in range; these observations are neither exceptions installed in a policy nor evidence of a repaired upstream release.

| Package and advisory | Source check | Boundary |
| --- | --- | --- |
| keccak 0.1.4 / 2026-0012 | `src/lib.rs` guards the affected ARMv8 assembly module with both `target_arch = "aarch64"` and feature `asm`. The Builder **host** target is x86_64 Linux and keccak selects no features. | The backend is not selected. This is not a claim about a different host architecture or the runtime guest. |
| rand 0.8.5 and 0.9.0 / 2026-0097 (two rows) | In both versions the thread-RNG reseed diagnostics call crate-local macros whose logger callbacks are compiled only with feature `log`. The selected feature set of **each** rand omits it. Sources: `src/lib.rs` and `src/rngs/{adapter/reseeding,reseeding}.rs` in 0.8.5 and 0.9.0 respectively. | The logger callback prerequisite is absent, not the thread RNG. Other crates using logging do not enable this per-package feature. |
| crypto-bigint 0.5.2 / 2026-0387 | The version is below the patched range (≥0.7.6). The inverse tree reaches it only through elliptic-curve 0.13.8; both the direct route and the one via ecdsa 0.16.8 converge at k256 0.13.4, whose only direct parent is sp-core 43.0.0. In `sp-core/src/ecdsa.rs` the inspected k256 signing/recovery branch requires **no std**; the selected native `std,full_crypto` branch uses secp256k1. | The selected dependency is not a patched package. The finite source exclusion below rests on its only direct consumer and the genesis host boundary, not a timing test. |

Of the 28 selected registry alerts, 21 have a feature/target prerequisite absent in this source selection (5 zstd, 13 Hickory, 3 here). The other seven require caller or native-build evidence: two Hickory wire cases, four zstd cases and crypto-bigint 0387. None of these source decisions replaces fresh advisory coverage, independent review or the actual Builder producer/ELF receipt.

**0387 native backend and operands.** The selected sp-core dependency has no alias for k256 and its manifest declares `build = false`. A Rust syntax check (syn 2.0.98, no macro expansion or product compilation) inspected every top-level item in all 22 Rust files under its `src/`. All nine explicit `k256` identifier tokens belong to four items in `ecdsa.rs`: the key import, signature type, recovery implementation and signature conversion. Each item's own cfg requires `not(feature = "std")`; none survives the selected host cfg. Unguarded and std-only reference controls both failed the same check. This covers explicit authored references, not generated machine code. Reopen if another direct consumer, alias, generated call or different feature selection supplies a path.

In `sp-io 48.0.0`, native ECDSA verification and recovery use the selected sp-core backend or the version-specific secp256k1/libsecp256k1 implementation. Host ECDSA generation and signing require `KeystoreExt`; the GenesisBuilder caller supplies fresh basic externalities without that extension. Guest-provided bytes need not be public: the source exclusion rests on **which backend receives them**, not on guessing their sensitivity. As a separate static check, the saved guest imports compressed secp256k1 recovery v2 and no ECDSA generation/signing function; it does import sr25519 generation/signing. An import does not prove an invocation or provision a keystore. Pending independent confirmation, no path from this reviewed native caller into the named bigint backend has been identified. No secret-dependent timing, ELF-wide absence, Wasm implementation security or unrestricted CLI guarantee was measured.

**Fixed-basis countercheck for 0387.** In both captures of `1eef1dbd…`, scanning the full platform resolve graph for incoming edges to crypto-bigint, elliptic-curve, ecdsa and k256 at the versions above gave exactly five. Every endpoint is in the 585-package Linux normal/build tree; every edge has normal kind and no target predicate. The only direct consumer of crypto-bigint is elliptic-curve (dependency name `crypto_bigint`); the only direct consumer of k256 is sp-core (unaliased). Within this subgraph k256 depends on elliptic-curve directly and via `ecdsa_core`, its alias for ecdsa. Public re-exports exist: elliptic-curve exports `crypto_bigint as bigint`, and k256 exports `elliptic_curve::{self, bigint::U256}`. Dependency edges establish package identity, not absence of callable code.

Across these five crates all 211 published regular file members in each capture matched the sealed hashes, the corresponding extracted sources and the checksum-verified archives (Cargo's unpack marker excluded). Replaying the syntax check against both sp-core extractions found the same nine explicit k256 identifiers across four guarded items in 22 source files; both negative controls were rejected. The sealed feature trees select sp-core std and full_crypto. This supports the authored native-backend restriction above; it is not macro-expansion coverage, a timing measurement, a global crypto exclusion, independent approval or a build.

## Native DNS boundary of the guarded Create caller

For registry Hickory 0.25.2 rows 0119 (name encoding) and 0491 (message decoding), the relevant question is whether Script 04 supplies an active native resolver or an input to its wire codec, not whether the dependency is in the tree. At construction basis `949af0e8…`, the reviewed finite route supports a **conditional source exclusion**, pending independent confirmation:

- **Outer caller.** Builder19 `bin/main.rs` sets up simple stderr tracing and runs the parsed command. The Script 04 Create branch reads the selected code, constructs `GenericChainSpec<()>` with name, ID, properties and chain type, and applies the named preset. It never sets boot nodes or telemetry endpoints: the built client spec has an empty list and no endpoints. The relay-chain string and para ID are merged as JSON metadata **after** genesis serialization, not parsed as peers. This path does not start a libp2p/litep2p transport or pass DNS messages to a codec.
- **Guest/host boundary.** In `sc-chain-spec 51.0.0`, `GenesisSource::resolve` obtains the named patch; `json_container(true)` uses the default config plus that patch to build raw storage and insert the selected code. `GenesisConfigBuilderRuntimeCaller` calls the guest with fresh `BasicExternalities::new_empty()` for preset lookup and state construction. Its extra host-function type is unit. The extension map starts empty; the caller installs no network provider. `CallContext::Offchain` selects an executor heap strategy, **not** an offchain worker. The SDK's network state and HTTP host calls require an installed `OffchainWorkerExt`; the host signatures alone do not provide one. Neither the patch nor the resulting storage is interpreted as incoming DNS wire data on this route.
- **Exact fixture, separate check.** The preserved compact-compressed guest `9e6616cb…` yielded 7,746,613 uncompressed bytes (SHA-256 `7e8053b066da8c4778b839ed35d78a97609d65642d0cdf03f518d85341b602a3`). Static Node 22.23.5 module inspection, without instantiation, found 43 imports, all from `env`; its only offchain-named imports are index set/clear, not worker HTTP or network state. The ordered import descriptor JSON hashes to `6355ff9567f3ef7e62ba09a3a3743c7fc246d90c1d8319a789ec18d37b400075`. This corroborates the exact fixture, not every allowed guest; the source argument above must stand independently.

The inspected Builder entry and library, chain-spec builder and genesis caller, executor, basic externalities, extension map, I/O host and tracing sources matched their sealed archive members. Reopen on any change to the command, network initialization, guest-to-host capability set, externalities provider, or dispatch/serialization path. This is not a DNSSEC guarantee, an exclusion for actual networking commands, an ELF call-graph proof, or a successful genesis export.

## Advisory refresh — 2026-12-04

At 09:50 UTC an isolated Git checkout fetched HEAD directly from `https://github.com/RustSec/advisory-db.git`: commit `5cbfe494a310f0527586e8caed26224659dc12c5`, tree `93807af9bf73a4685f185f7e3916758ab1ffdaa9`, a descendant of the historical DB. The checkout was clean. Cargo Audit 0.22.2 scanned both unchanged locks with `--no-fetch --no-yanked --json`, no ignore/target/severity filters and no stale override. Both exited 1 with findings. The JSON reports 1,597 advisories but omits the DB commit; the separate Git check binds the revision. No Builder compilation or execution took place.

| Lock / Linux normal-build selection | Material lock rows | Selected rows | Delta from historical selection |
| --- | ---: | ---: | --- |
| Maintained (585 packages) | 53 | 37 | +9, none retired; all 28 earlier selected advisory files unchanged |
| Original archive (589 packages, comparison only) | 108 | 92 | +11, none retired; not the maintained build |

Material means vulnerabilities plus unsound warnings, as in the original join. The raw report SHA-256 values are `c6de3bdfd5d9eecc874f9f232ec1d62d18c2737913e659a4807d1ac3b41c0be7` (maintained) and `696ee39a29380a8ca310fe68f6269ca273bb49616b608dba1b64bdab280b6696` (original). For the maintained selection, sorted LF-terminated `advisory|package|version` lines after exact registry-source matching hash to `22dc18bc7da8f0002232641308834682e8b07486437585709b76329eb63603a0`. Nine selected unmaintained warnings are separate; chrono 0.4.40 / 0543 is new in that category.

| Newly reported maintained registry package | RUSTSEC-2026 suffixes | Next decision |
| --- | --- | --- |
| hickory-proto 0.25.2 | 0549, 0550, 0551 | DNSSEC prerequisites checked on the combined trial below; repeat on feature or source drift. |
| wasmtime 36.0.20 | 0566, 0569, 0571 | The isolated 36.0.21 resolution below clears these three matches at this DB revision. The maintained lock still selects 36.0.20. |
| url 2.5.4 | 0592 | 2.5.9 satisfies the primary patched range; the combined lock trial below removes this registry finding. |
| curve25519-dalek 4.1.3 | 0620 | The listed patch begins at 5.1.0. The stable-compiler exclusion on 4.1.3 below is conditional, not a version fix. |
| snow 0.9.6 | 0626 | 0.9.7 satisfies the primary patched range; the combined lock trial below removes this registry finding. |

**Path-package countercheck:** diffing advisory files for the three maintained path package names adds only the three Hickory entries above. At base 0.24.4, 0549 is explicitly unaffected (<0.25.0-alpha.3); 0550 and 0551 remain in range. Those two need a path-source disposition independently of the 37 registry rows; see the combined trial below. A registry-only scan would silently omit them. No current approval follows from the historical 81-row worklist.

## Wasmtime 36.0.21 resolution trial (not installed)

Start with a separate copy of the prepared Builder19 manifest and maintained lock `84f701e7…`. Cargo 1.94.1 `update --offline -p wasmtime@36.0.20 --precise 36.0.21` resolved with the cached index in a network-disabled Linux container. Locked platform metadata and normal/build tree generation succeeded without compiling Builder19. Trial lock SHA-256: `092b8803fb776d915300575a65599ecc43ede70a2434d69285c3c82c7afc795e`. Reuse a regenerated trial only if its digest matches; `--precise` pins Wasmtime, not every coupled update.

The lock changed 29 package versions, not one. Of those, 26 occur in the selected Linux tree; internal-fiber, internal-winch and winch-codegen changed only in the lock. The selected set still has 585 package identities, with identical displayed feature sets after one-to-one version substitution, including proc-macro entries. Cranelift codegen is 0.123.21; some companion crates resolved to 0.123.23. Matching names/features do not imply matching code or a new source approval. Trial tree SHA-256 (`--prefix none --format '{p}|{f}'`): `023a0d61f9997e1f95f74956709722da8d56825a31d0d9a624636a74ec96e4ba`.

Cargo Audit 0.22.2 at the same clean RustSec commit `5cbfe494…` still exits 1. Material lock rows fall from 53 to 50. The selected registry set falls from 37 to 34: exactly Wasmtime 0566/0569/0571 leave, no selected finding enters. All three primary records include 36.0.21 in their patched 36.x range. Report SHA-256 `5cac2ef1376389c12a3d9e07f5ff8f95e44b9c4f4b11e4bbbab95d3b81d467eb`; selected identity digest `6068b480778b07addb221d1bc7160cdee551ec5f5376fbd4fd268666f6d6bbd2` uses the refresh convention above. The two additional local-source rows remain independent. This is resolver and audit evidence only: neither compilation compatibility nor preset behavior was tested. Do not copy the candidate over the maintained lock, update its security pins, or reuse the old construction review solely on this result.

## Combined correction screen (not installed)

Three independent copies started at the Wasmtime trial lock `092b8803…`. Cargo 1.94.1 ran `update --offline -p url@2.5.4 --precise 2.5.9`, `update --offline -p snow@0.9.6 --precise 0.9.7`, or both in that order. The missing snow archive was acquired into a private cache and matched the crates.io index checksum before offline resolution. Locked target metadata and normal/build feature trees succeeded in all three network-disabled runs; none compiled Builder19. Each graph retained 585 selected package identities with identical displayed feature sets after its version substitutions.

| Trial | Version changes beyond Wasmtime trial | Lock SHA-256 | Material lock / selected registry findings at 5cbfe494 |
| --- | --- | --- | --- |
| url only | url 2.5.9, form_urlencoded 1.2.3, idna 1.1.0, percent-encoding 2.3.2 | `9f5cb0da5d6dbd913e4b55772b5e8bdf7a5afe44251898652d267b54396e884e` | 49 / 33; only 0592 removed |
| snow only | snow 0.9.7 | `8cee737b6e9aa2e08efa3933586b364cc04adbeac685c2796d99e8a8b9144ec7` | 49 / 33; only 0626 removed |
| Both | The same five substitutions | `e7ecca7cce3f80e3504def96349ac1057e473b0f4ae2619b4868c6c0c59328eb` | 48 / 32; both removed, none added |

All three audit invocations still exit 1. Relative to the **maintained** lock (`84f701e7…`), the combined trial removes five selected findings (37 → 32), three from Wasmtime and one each from url and snow. The selected identity digest is `64b879d8d960e911ad217fc14912d8be4b93b8776d1a3d701984f7da162dd6d0`; combined report and tree SHA-256 are `b2d008f021262e250b5f2ac0fb6276f925b2aa6a08fbfbf42c8d7779e7b0adfe` and `75ea6e0c9f6630d1963874217cda151293c5416a51b295a8d0df81af98f1334e`. Range matches, path-source review, new dependency bytes, producer provenance and executable behavior are distinct checks; previous independent approvals do not transfer.

**Reconstruct for review only:** in a separate directory copy the unchanged `maintenance.lock` with SHA-256 `84f701e7f87d8c21b31583b9dfaac8d13069401cea6e9a42c83f8a67dad55459`. Apply the [combined trial delta](builder19-combined-trial.patch) there using `git apply --unidiff-zero` only after verifying that base. Require the exact combined digest in the table before reuse. This roundtrip reproduces the tested bytes without relying on a particular mutable Cargo index. The patch is a private review input, not a project build dependency or permission to replace the maintained lock.

## Remaining December advisory delta on the combined trial

At trial lock `e7ecca7c…`, five of the nine new registry rows leave the affected version ranges. These four remain reported among the 32 selected registry findings. The local source is counted separately. The Linux normal/build feature tree and platform metadata agreed on the three package/feature selections; the reviewed registry files matched their published archive members. This is a source review using the proposed producer settings, not a build receipt or independent approval.

| Package | New 2026 rows | Evidence and reopening condition |
| --- | --- | --- |
| Registry hickory-proto 0.25.2 | 0549, 0550, 0551 | The primary records concern DNSSEC negative-answer or proof validation. `src/lib.rs` admits `dnssec` (including its validation handle in `dnssec/mod.rs`) only for `dnssec-aws-lc-rs` or `dnssec-ring`. Neither is selected by `futures-io,std,tokio`. No wire-parser exclusion or DNSSEC repair follows. |
| Local hickory-proto 0.24.4 | 0549 unaffected by range; 0550, 0551 in range | Independently of registry audit output, 0.24.4 is below the first affected 0549 version. For the other two, `src/rr/mod.rs` and `src/xfer/mod.rs` guard DNSSEC validation with `dnssec`, absent from `mdns,socket2,tokio,tokio-runtime`. The two path rows are **not** included in the 32. Reopen either Hickory conclusion on a feature, module-gate or producer change. |
| Registry curve25519-dalek 4.1.3 | 0620 | For this specific crate version, `build.rs` emits `cfg(nightly)` only if `rustc_version` reports Nightly. Both the IFMA module and AVX-512 runtime selection require that cfg. The proposed Script 02 producer pins stable rustc 1.94.1, empty RUSTFLAGS and no injected cfg. Thus x86_64 SIMD may be compiled without the affected AVX-512 branch; runtime CPU capability alone cannot select code absent at compilation. This does not rely on signatures being unused, imply a patched 4.x crate or transfer to a different toolchain/override. Verify these premises in the new source capture and eventual compiler evidence. |

**Candidate decision:** prefer the combined lock to the Wasmtime-only or unchanged lock **for a new source-only capture**: five exact, newly reported registry coordinates are removed, no selected registry finding enters, and the remaining delta has named source prerequisites. The candidate must get its own source identity and independent decision. This recommendation neither modifies the project lock nor grants compilation, installation or Script 04 execution.

## Combined source-only capture

At checkout `66397df3`, an isolated copy of the project inputs differed in exactly two files: the reproduced trial lock `e7ecca7c…` and its maintenance contract, which named that lock and set source review to unreviewed, with no target or approval digest. The pre-compilation source gate refused that proposal. The public Script 02 source-only run `attempt.xetGMF` succeeded. Its source receipt SHA-256 `2ebb236c310bc6d7affb1a597e29f9fb7e4b0357aecc63e703f21db760aa7329` binds equal before/after hashes `fe095ebb6cfd61e9726d82aaec68195ccafa84d77832dc822be34791b35ef1b9` and canonical construction digest `3c2526b2cc41f80d3be7c6bf389330ab56e6231ab7544e8615a98778986a5317`. No artifact receipt or executable was emitted; the target contains only Cargo's compiler-information cache.

Compared to the unmodified-lock preparation at `949af0e8…`, both inventories contain 688 package IDs, with 34 version substitutions and one changed common package snapshot (Builder19 root containing the new lock). Caller closure, tool identities and restricted environment match. In addition to the expected lock, source, package, metadata and feature-graph fields, the **host field differs**: Script 02 records `uname -a`, and the two default container hostnames differed. No other host field changed. The new digest identifies an actual capture, not a basis proven repeatable for the future producer. The hostname was retained, not deleted or rewritten in the receipt. The old project lock and acceptance remain untouched.

**Fixed-host reproduction (source only).** Two fresh containers with explicit hostname `deos-builder19-review` used the same read-only proposed project, pinned tools/image and native inputs. Each had its own writable HOME, Cargo cache initialized from registry archives/index (no extracted package sources), and empty evidence directory. Script 02 allocated distinct attempt paths. Their untouched `construction-basis.json` files compared byte-identically: 10,095,797 B, file SHA-256 `a25bb19b622d2d8173e7ceb092a688b0d455f20dc24e4fa024240559811a6571`; SHA-256 of compact `JSON.stringify` was **`1eef1dbd6b5b1eff7fc96384bb1f033f09a88d3ba1bbe5487aa0c2f65e5cbc18`** in both receipts. Only the nodename in the canonical host field differed from the first combined capture `3c2526b2…`.

| Attempt | Source receipt SHA-256 | What was verified |
| --- | --- | --- |
| `attempt.g6wOre` | `ad6e53732e80dc3b2408217ce8c9e3af67e2fb2ae53368b55c338d0d47fa275d` | Raw before/after inputs equal within this attempt; target contains no executable. |
| `attempt.FhIWbZ` | `338da0e0c419edc1ac1de34c25e670b314ea7a9525cf48edcc631eb5579fb3f8` | Same checks on a separate extraction; all six caller digests again match Git blobs at `66397df3`. |

Use `1eef1dbd…` for independent review, **not** as an approval. Raw receipts retain attempt-specific paths and are not expected to match each other. Both have `purpose=source-only`, `securityQualified=false` and no approved target; neither is a Builder ELF producer receipt. This control establishes repeatability in the stated input layout, not across arbitrary hosts or toolchains.

## Independent fixed-host review

**Decision: defer construction.** The read-only review of `1eef1dbd…` at `717d51a6` completed with three usable reports: inventory and caller reviews were degraded; the producer-route review completed but did not qualify an ELF. The merged report (run `p29-fixed-basis-independent-review-r2`, delivered SHA-256 `a49b5ecc687042605a37e107e0f480b07d852074ed97ded6f196ce400bd64d56`) supports withholding approval, not a finding that a future binary is vulnerable. Neither the historical acceptance nor the live lock changed.

| Lens | Supported finding | Unresolved boundary |
| --- | --- | --- |
| Inventory | Five changed registry coordinates fall in RustSec patched ranges. Four unchanged-version prost-build/derive package records change dependencies on heck or itertools. | Distinguish selected build/proc-macro edges from lock-only changes; no generated-code difference was demonstrated. Independently reconcile the 48 material / 32 selected registry rows, historical 81 and 14 substitutions, including three local source identities, against archives and Git blobs. |
| Caller | The cited Hickory and native ECDSA restrictions concern particular host APIs; zstd 0397/0400 concerns the inspected stream reader. The source checks include the conditional Hickory DNSSEC and Dalek compiler guards, not an ELF measurement. | Check remaining direct k256/crypto-bigint consumers. Script 04 accepts a supplied Wasm path; its post-Create raw-code check does not authenticate that input before execution. Independently inspect the immutable saved guest's full hash/imports before any separately approved invocation. |
| Native producer | Script 02 can retain a target directory, but its normal artifact messages do not establish which effective zstd definitions and object bytes entered the final ELF. Neither the absence of an explicit legacy macro flag nor a multithreading-related object name proves the corresponding configuration. | Demonstrate the capture method on an innocuous fixture first; preserve effective definitions and commands through object, archive, selected members and final linkage. Changed capture inputs need a new basis and review; only the real admitted build could produce evidence for its own ELF. |

## Selected Protobuf generator edges

All five dependency changes identified in the four unchanged-version generator records are selected Linux inputs. Compare exact registry IDs and edge kinds in `metadata.resolve.nodes[].deps` with membership in the sealed normal/build feature trees of maintained basis `949af0e8…` and both copies of `1eef1dbd…`. Each changed edge is an unconditional normal dependency **of the generator**. The generator's role in its consumer is separate:

| Consumer and incoming edge | Generator | Generator dependency: maintained → proposed |
| --- | --- | --- |
| sc-network 0.58.0, build dependency | prost-build 0.13.2 | heck 0.5.0 → 0.4.1; its itertools stays at 0.13.0. |
| litep2p 0.14.3, build dependency | prost-build 0.14.1 | heck 0.5.0 → 0.4.1; itertools 0.14.0 → 0.10.5. |
| prost 0.13.5, normal dependency on proc-macro | prost-derive 0.13.5 | itertools 0.14.0 → 0.10.5. |
| prost 0.14.1, normal dependency on proc-macro | prost-derive 0.14.1 | itertools 0.14.0 → 0.10.5. |

Both old and new helper versions already appear elsewhere in the package selection in **both** resolutions. Comparing selected package sets therefore misses which implementation each generator uses. The sc-network and litep2p build scripts specify one and six protobuf inputs respectively. The generators use heck for identifier casing; prost-build 0.14.1 uses itertools in code generation and external path handling; both derive crates use it for duplicate detection. Across all three captures the two build scripts, seven input schemas and six cited generator source files matched the corresponding sealed inventory hashes and verified crate archive members.

This is static evidence of build inputs. Neither build script, protoc nor the proc-macros were run in this check. It demonstrates neither changed generated Rust nor equivalence: keep these edges in the construction review regardless of whether a later admitted build produces identical output.

## Fixed-basis registry row ledger

[Exact material rows by source and Linux selection](builder19-fixed-rows.tsv) are the review input, not a disposition or independent sign-off. Cargo Audit 0.22.2 rescanned the staged lock in `attempt.g6wOre` with the same clean RustSec checkout `5cbfe494…`, no fetch and no yanked check. It exited **1**; its JSON was byte-identical to the combined trial report `b2d008f0…`. This is a replay at that revision, not a newer advisory refresh.

For each of the two fixed-host attempts, compare the metadata coordinates and feature tree to the sealed basis `1eef1dbd…`; resolve the tree's package lines, checking local paths, to 585 unique IDs. Join each vulnerability and unsound row on exact name/version/source to its unique lock record and verify the checksum; retain advisory ID and kind. For every joined coordinate present in platform metadata, the sealed inventory and actual registry archive SHA-256 also equal the lock checksum in both captures. The two independently extracted inputs produced the same LF-terminated TSV (SHA-256 `c3bb653f1058fe91c693fa4844967463a5f063e7a1e3886c8036e252f49c1415`).

| Scope | Vulnerability rows | Unsound rows |
| --- | ---: | ---: |
| In the normal/build tree | 21 | 11 |
| In platform metadata, outside that tree | 15 | 0 |
| In lock only, outside platform metadata | 0 | 1 |

The lock-only row is `event-listener 5.3.1 / RUSTSEC-2026-0221`. All 48 reported material rows identify crates.io registry packages; none tests the three local substitutions. The 781 lock entries, 688 metadata packages, 585 selected package IDs and 32 selected findings count different things. No compiled unit, changed generator output, source-level applicability or ELF property follows from this join.

## Fixed-basis source payload

Both copies of `1eef1dbd…` were checked against GNU tar extractions in a network-disabled, read-only container with temporary scratch. The check did not run package code or reuse the producer's archive parser. It recomputed the construction digest for each arm and joined every registry archive to its exact name/version/source checksum in the combined lock. The 688 metadata packages comprise 684 registry packages, three local substitutions audited above and the prepared Builder19 root. This is coverage of the proposed inputs, not evidence that all 688 would compile.

| Input | File comparison, per capture |
| --- | --- |
| 684 registry archives | Both caches matched their archive pins. The extracted and sealed file lists matched all 24,254 regular archive members (273,374,502 uncompressed bytes); SHA-256 matched for each file and the staged modes matched the receipt. The only extra files were 684 Cargo unpack markers, each `.cargo-ok` containing exactly `{"v":1}`. |
| Builder19 root | Both `source.crate` files matched `2d0eaaa8…`. All 37 archive paths were present with no extras; 35 files were byte-identical. The original copies of Cargo.toml and Cargo.lock matched the archive. |
| Two root overrides | The prepared manifest is the original plus exactly the three specified local crates.io patches (SHA-256 `6db79cb0177a8e16aa00b461412fd9b1cbf9ee5c974dd7f7d82f1a0eb81aa2d9`). The replacement lock matched the independently replayed trial patch against live lock `84f701e7…`, yielding `e7ecca7c…` in both arms. |

Run `p29-builder19-fixed-archive-members` exited 0; result stdout SHA-256 `618dd1abcd6c4255a55cb11b1e08b070673ec97d8c088701074c08dd089a8dbd`. For reproduction, hash compact JSON of ordered triples `[packageId, archiveSha256, memberListDigest]`: registry packages in sealed order, then the root. Each member list is compact JSON of sorted `[relativePath, originalFileSha256]` pairs, excluding unpack markers and using original root members. Ledger SHA-256: `f5dc30c758565c0499affb7dd8588e625ef31a30fae8ba596cd70bac6a07b082`. This checks source identity and allowed transformations, not advisory applicability, native compiler flags or ELF linkage.

## Native capture method: controlled fixture only

The [fixture](builder19-native-fixture/check.sh) uses synthetic C and Rust sources only. In the fixed review image `1f1453fb…`, mount that directory read-only at `/fixture`, the pinned Rust 1.94.1 toolchain at `/tc` and an empty writable directory at `/out`; run `RUSTC=/tc/bin/rustc bash /fixture/check.sh /out` with networking disabled. No project, dependency source, guest or Builder binary is required. The fixture records its own explicit command lines, working directories and compiler response files.

GCC 13.3.0 compiled the same source twice: one translation unit used a headerless source default (7); the other overrode it (13). A separate macro dump using the same options confirmed the definitions; the **actual compiler-saved preprocessed inputs** contained the corresponding expanded return values. GCC's saved intermediate alone did not retain the definitions. Both objects matched byte-for-byte when read from the static archive and each bundled Rust rlib. Both rlibs held both C members; archive membership alone could not distinguish the final selections.

| Rust caller | Linker extraction reason (member / symbol) | Unreferenced C symbol | Executed result | ELF SHA-256 prefix |
| --- | --- | --- | ---: | --- |
| First | libbridge.rlib(first.o) / first_value | second_value absent | 7 | `fb6fbce82d2be9ec` |
| Second | libbridge.rlib(second.o) / second_value | first_value absent | 13 | `5c46e976d9032788` |

The same native archive `f6f14e617928b3c802d65a3e302f0daa522d32ade3455c554707b9fa9f4a7eca` fed both links. LLD extraction records, final symbol tables and executed synthetic values agreed in each arm. The fixture supplies compiler and link diagnostics explicitly, unlike Script 02. It does **not** observe arbitrary Cargo children or transient child response files, prove zstd configuration, or attest any Builder ELF. A diagnostic rerun cannot qualify an earlier unobserved ELF. Demonstrate capture at the producer's child-process boundary and bind any changed flags, tools or wrapper to a fresh independently reviewed basis before compilation.

**Cargo child-process control.** With the same container mounts, run `bash /fixture/cargo/check.sh` with an empty `/out`. This [dependency-free Cargo variant](builder19-native-fixture/cargo/check.sh) makes a synthetic build script launch two C compilations and one archive operation per arm. Explicit fixture shims record the working directory, NUL-delimited tool arguments, invoked tool hash and direct response-file bytes before exec. The compiler driver routes the assembler through the shim directory; Cargo/rustc route the link driver there explicitly. The check matches calls by working directory and input/output names, not timestamps. This is a declared diagnostic route, not a transparent observation of the original producer.

Both frozen release builds retained deleted C/archiver response files, actual GCC preprocessed inputs, assembler invocations and the driver's temporary LLD response. Both C objects matched the members of the native archive and the Cargo-produced rlib. The final linker response named that rlib, the extraction report and the hashed-deps output; its output bytes matched Cargo's exposed binary. Only first.o was selected in arm 1 (result 7; ELF `d245197dfa0ef82c…`), only second.o in arm 2 (result 13; ELF `b8282ffa0c582a6a…`). Replaying the first trace read-only passed; hiding only the saved final linker response made it fail, even though the ELF, symbols and map were still present.

This test captures the named native tools and the fixture's response-file formats, not every process, compiler frontend, nested response or real cc-rs invocation. Script 02 restricts PATH and constructs a clean build environment; the fixture instead sets a target linker, supplies `-B` and requests preprocessing and LLD diagnostics. Its evidence cannot be assigned to `1eef1dbd…`. A producer proposal must bind all such inputs, define handling for actual C/ASM/build-script branches and retain the same-attempt evidence; any changed construction basis requires fresh review. No Builder or zstd was compiled here.

## Proposed Linux producer capture profile

**Design for review only.** Select an explicit Linux diagnostic producer profile in a separate candidate, not an operator-supplied prefix on PATH, a replacement at a previously pinned tool path, an inherited environment override, or a rebuild of an unobserved ELF. Keep the existing clean build and source-only gates intact. Script 02 at `717d51a6` drops arbitrary CC/AR/linker settings via `env -i`; the current provenance schema does not attest fixture shims. There is no capture-enabled construction approval. Do not mount the fixture scripts into a Builder attempt.

**Pre-build census.** The two fixed bases select `zstd-sys 2.1.2+zstd.1.5.7` with only `std` and a build edge to `cc 1.2.58` (resolved feature `parallel`). In `zstd-sys/build.rs::compile_zstd`, the proposed GNU/Linux x86_64 branch without an override enumerates 7 common, 14 compression and 4 decompression C sources, then adds `huf_decompress_amd64.S`. Both captures give SHA-256 `7182179f32a9b2b54c0052b31c1ca5a5e0d6b735551d19a8cd857799af46cf13` over compact JSON of ordered `[crateRelativePath,fileSha256]` pairs (build-script directory order, sorted non-xxhash C names, then the assembly input). This is an expected set, not 26 observed compilations. Compiler-family/flag probes are separate from product objects; `zstdmt_compress.c` membership alone says nothing about threading.

| Stage | Proposed requirement and refusal condition |
| --- | --- |
| Source-only identity | Bind profile version, immutable image and toolchain identities, observer/verifier file bytes and executable modes, exact executable paths/hashes, routing environment and diagnostic arguments in the same construction digest used at build admission. Include them in input-drift checks and reject absent/extra/changed inputs. The tools include GCC driver, cc1, assembler, archiver, collect2 and rust-lld; the original seven-tool snapshot alone is insufficient. Verify exact caller closure and two fresh fixed-host captures before resubmission. |
| Child routing | In the producer-generated clean environment, set only fixed `CC_x86_64_unknown_linux_gnu`, `AR_x86_64_unknown_linux_gnu` and `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER` for the diagnostic routes; admit no higher-precedence raw-target spelling, inherited FLAGS or Cargo-config overrides. Use reviewed absolute tools and a fixed GCC `-B` helper directory for as/LLD plus explicit linker selection. Account for other crates and probes using these target-wide settings; restrict zstd evidence classification to the pinned source, package build unit and attempt OUT_DIR, not a command basename. |
| Translation units | Capture invocation identity, cwd, ordered argv, response-file bytes before disappearance, effective options, inputs/outputs and exits. Give parallel invocations separate records; refuse collisions, unsupported response formats or unaccounted outputs. Retain the actual preprocessed C/assembly, object hash and supporting same-options preprocessing diagnostics. Test effective legacy level at the decoder and presence/absence of the multithreading define at its guarded sites; a command-line grep, macro dump divorced from the invocation, or `ZSTD_MULTITHREAD=0` at an ifdef is not proof of exclusion. |
| Archive and final link | cc-rs `assemble` can issue multiple GNU ar `cq` batches and a separate `s` operation. Check the completed archive, not just one call: tie each expected object to a unique member by bytes, then to rustc's bundled rlib. Retain the actual final link response(s), extraction reasons and map; distinguish selected members, discarded sections and unselected members. Verify the same-attempt link output through Cargo's final ELF and original producer receipt. Refuse missing evidence rather than certifying an uninstrumented rerun. |

**Independent design review.** For the proposal at `2f08ad46`, all three reports in `p29-native-capture-profile-review` were usable; the delivered report SHA-256 is `11f288f8674699fcd4e485840131da0368d371ab67a6a12119e5b6f6a68cc9a7`. The review supported the expected source census and did not reject the three routing settings. It required a completion rule before proceeding. The judge evaluated the synthesis, not every original claim. No prototype, launch environment or ELF was qualified by the review.

**Launch owner.** A reviewed host-side launcher, not the build script or an environment variable, records the container engine's actual image ID, container ID, tool/input mount sources, destinations and read-only flags, fixed hostname, network mode and fresh writable work/output mounts. It compares these to the profile before starting the job and retains the inspection record outside the build's writable directories. Bind the invariant launch contract to the source basis; bind the actual inspection digest and unique attempt ID to the receipt. Only declared fresh attempt paths/IDs vary; never normalize tool identities or allow a writable overlay of an input. Trust is local to the operator's launcher/engine, not remote attestation.

| Required role | Completion evidence under the proposed diagnostic profile |
| --- | --- |
| Build unit and probes | Record actual target, effective build-script environment for the declared input keys, Cargo package/unit and OUT_DIR. Tag probes separately even when they reuse a filename. Preserve stdout, stderr, status and signal behavior seen by cc-rs; diagnostics use a separate sink. Compare supported/unsupported flag and compiler-family probes with the uninstrumented control. |
| GCC and descendants | Pin each role's actual executable identity. For every required driver, cc1 (C and preprocessed assembly), assembler, archiver, final link driver, collect2 and LLD invocation, require a start **and** terminal record with the same attempt, unit and unique invocation ID; retain ordered arguments and auxiliary inputs before deletion. A tool hash or pre-exec log alone counts only as availability/intent. If the route cannot observe a required role, mark diagnostics incomplete; do not infer execution from the parent. |
| Objects and sections | Join produced objects by input/output identity, not time or PID order. Require every expected archive batch and the final index. Test three outcomes: a retained section and a discarded section of the same extracted member, and a member never extracted. Use identified map/section evidence plus extraction records and ELF checks; a nonempty map is insufficient. |
| Receipt writer | Require exit zero, one successful Cargo finish, exactly one matching root package/bin/profile/target executable artifact, a non-null ELF subject and matching same-attempt final-link output bytes. A verifier checks the role records and hashes their ordered contents into a versioned evidence manifest. The original producer receipt must bind that manifest digest, launch record, construction digest and ELF size/hash together. Missing, duplicate, ambiguous, stale or foreign-attempt records mean incomplete diagnostics even with a valid ELF. Stock `finish` at `2f08ad46` does not enforce this: its complete flag need not imply a non-null subject and it has no diagnostic-manifest field. |

The [independent review packet](builder19-native-admission.md) maps each mandatory role to its expectation source, same-attempt completion check and downstream consumer; its input sheet distinguishes sealed baseline identities from the missing instrumented candidate.

**Fixture decision:** the [isolated receipt controls](../../architecture-experiments/tracks/actors/assurance.md#p29-isolated-native-receipt-controls) passed for a harmless pinned cc-rs workload. No production producer route was tested. Any separate producer candidate requires a decision on its own scope, two fresh fixed-host source-only captures and independent review before construction. The fixture must not become a project dependency. Existing lock, acceptance, build admission and separate ELF/guest execution decisions remain unchanged.

## Reproduction

In the read-only staged Builder19 crate, Cargo 1.94.1 `tree --locked --offline --target x86_64-unknown-linux-gnu -e normal,build --prefix none --format '{p}'` produced 585 distinct package identities. Repeating Script 02's `tree --locked --offline --edges features,normal,build --target x86_64-unknown-linux-gnu` matched the prepared feature tree byte for byte. Plain and feature tree SHA-256: `e269175313fae3ca1c214212d2792221bbfae5bc1c42a5c0e710fbb21c5de8e4` and `c2270700f593fcfd69de67fee543b7c4bd0d22951eb8c409c25eb2f3c301f044`.

Resolve every tree name/version to exactly one package in the prepared platform metadata; confirm the displayed path for each local package. Join the maintained report's vulnerability list and unsound warnings to this set by exact name/version/source, then compare the selected advisory IDs and package identities to the original rows. Classify absent archive coordinates by the versions and sources now selected. Never join by advisory ID alone, or treat the metadata inventory (688 packages) as a build-unit list. This map supplies review inputs, not an approval.
