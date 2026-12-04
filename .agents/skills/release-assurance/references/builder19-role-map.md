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

## Reproduction

In the read-only staged Builder19 crate, Cargo 1.94.1 `tree --locked --offline --target x86_64-unknown-linux-gnu -e normal,build --prefix none --format '{p}'` produced 585 distinct package identities. Repeating Script 02's `tree --locked --offline --edges features,normal,build --target x86_64-unknown-linux-gnu` matched the prepared feature tree byte for byte. Plain and feature tree SHA-256: `e269175313fae3ca1c214212d2792221bbfae5bc1c42a5c0e710fbb21c5de8e4` and `c2270700f593fcfd69de67fee543b7c4bd0d22951eb8c409c25eb2f3c301f044`.

Resolve every tree name/version to exactly one package in the prepared platform metadata; confirm the displayed path for each local package. Join the maintained report's vulnerability list and unsound warnings to this set by exact name/version/source, then compare the selected advisory IDs and package identities to the original rows. Classify absent archive coordinates by the versions and sources now selected. Never join by advisory ID alone, or treat the metadata inventory (688 packages) as a build-unit list. This map supplies review inputs, not an approval.
