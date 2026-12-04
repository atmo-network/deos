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
- **Version changed (39):** the old registry coordinate is not selected. No newly selected registry finding appeared in its place in this audit. Check the replacement versions against each advisory's primary ranges and any non-version prerequisites before claiming remediation.
- **Local source (14):** the old registry coordinate is absent and a path package is selected on that line. A different source identity is not a fix. Bind each local patch and inspect its applicable source/features; the sibling registry Hickory version is separately classified.
- Of 44 maintained lockfile findings (vulnerability or unsound), 28 matched selected package identities; all 28 were already indexed. The other 16 are outside this Linux normal/build selection: quinn-proto 0.11.14 (7), rustls-webpki 0.101.4 (4), and one each for ring 0.16.20, h2 0.3.26, event-listener 5.3.1, libp2p-quic 0.11.1 and quinn-udp 0.5.4. This is not a current advisory refresh, an all-target exclusion, or evidence that Cargo compiled a binary.

## Reproduction

In the read-only staged Builder19 crate, Cargo 1.94.1 `tree --locked --offline --target x86_64-unknown-linux-gnu -e normal,build --prefix none --format '{p}'` produced 585 distinct package identities. Repeating Script 02's `tree --locked --offline --edges features,normal,build --target x86_64-unknown-linux-gnu` matched the prepared feature tree byte for byte. Plain and feature tree SHA-256: `e269175313fae3ca1c214212d2792221bbfae5bc1c42a5c0e710fbb21c5de8e4` and `c2270700f593fcfd69de67fee543b7c4bd0d22951eb8c409c25eb2f3c301f044`.

Resolve every tree name/version to exactly one package in the prepared platform metadata; confirm the displayed path for each local package. Join the maintained report's vulnerability list and unsound warnings to this set by exact name/version/source, then compare the selected advisory IDs and package identities to the original rows. Classify absent archive coordinates by the versions and sources now selected. Never join by advisory ID alone, or treat the metadata inventory (688 packages) as a build-unit list. This map supplies review inputs, not an approval.
