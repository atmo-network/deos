# str0m-openssl 0.7.0: compatible DTLS read correction

## Source and license identity

- Published package: `str0m-openssl 0.7.0`, archive `https://static.crates.io/crates/str0m-openssl/str0m-openssl-0.7.0.crate`.
- Actual shared vendor path: `template/vendor/str0m-openssl-0.7.0`, selected only by `template/tools/pvf-validation/Cargo.toml` via `str0m-openssl = { path = "../../vendor/str0m-openssl-0.7.0" }`.
- Verified archive SHA256: `0c4fd2de0fd9f7a6c05f620bbfe19d6b6551d16520ebf3620e770d5471a9f9a3`. The archive was read from the existing Cargo cache, not fetched anew.
- Published VCS metadata: repository `https://github.com/algesten/str0m`, commit `5f2183ce7c67117cd1960dfeb11bed11fc188b66`, path `crypto/openssl`. This is the archive declaration, not independent source-to-binary attestation.
- Archive manifest license metadata is `MIT OR Apache-2.0`. The archive contains no separate license text files. At the declared immutable commit, the upstream repository root contains only `LICENSE-MIT.txt`; public raw read of `https://raw.githubusercontent.com/algesten/str0m/5f2183ce7c67117cd1960dfeb11bed11fc188b66/LICENSE-MIT.txt` yields SHA256 `5b460f37be48ac4cf2181596181cc6cae432fc2caae05944873f380730829a4b` and Git blob `235abe2ca4c3a4f1987c30082485abb6bd6f01ea`, matching the existing DEOS `template/vendor/str0m-openssl/LICENSE-MIT.txt` notice.
- The upstream license text is staged verbatim as `LICENSE-MIT.txt` in this directory. No license text was guessed, altered, or substituted; only the published upstream notice is shipped.
- Archived `src/dtls_ossl.rs` SHA256: `eeb4b39f339f2a64158e332cb0efc04a27cd02c00e63006ebc9dba3718deb421`.
- Corrected `src/dtls_ossl.rs` SHA256: `56365e785dd489c0e6fe7d946dc5888c52b32f05730c12fab68b3a38cf13c0a7`.
- Every archived file other than `src/dtls_ossl.rs` and the normalized manifest is retained byte-for-byte, including `Cargo.toml.orig`, `README.md`, lockfile and VCS extraction metadata. The normalized manifest adds only the standalone workspace header and `[workspace]` table matching `template/vendor/str0m-openssl/Cargo.toml`; that manifest-only delta isolates the package regression owner, and package version, dependency and feature declarations remain `0.7.0` and unchanged.

## Existing correction

- Published 0.7.0 still contains the same DTLS read-count defect corrected in the DEOS 0.6.0 vendor source. The only production change is `Ok(n)` to `Ok(max)` in `IoBuffer::read` in `src/dtls_ossl.rs`: report exactly the bytes copied and drained, never more than the destination length.
- Seven regression tests are carried in `src/dtls_ossl.rs::io_buffer_tests`, byte-identical to the verified 0.6.0 test module (SHA256 `29cf443c07617a4fe7391325ac3652fdda5b6273e9bd0744e501cf5e8a521612`, 2444 bytes). They cover short, equal and larger destinations; repeated partial reads; zero-byte destinations with pending bytes; and an empty queue with positive or empty destinations.
- With incoming `ab` and a one-byte destination, the original reports two after copying one; with a zero-byte destination it reports two after copying none. The correction reports one and zero respectively and preserves the remaining queue. The empty-queue branch still returns `WouldBlock`; drain ordering, outgoing data, protocol/cipher policy, public Rust API, package version and C-facing declarations are unchanged. This is source-level API/ABI preservation, not a compiled native ABI comparison.

## Regression evidence and limits

- The source-level regression owner is the seven-test module in this package; it remains project-owned and requires no Skill or scratch path.
- The identical correction and test module were previously validated for `str0m-openssl 0.6.0` under `template/vendor/str0m-openssl/SECURITY-BACKPORT.md`: full selected-version provider tests pass all seven regressions; package all-target Clippy with `-D warnings` passes; package `cargo fmt --check` passes with package-local four-space formatting; direct compiled Rust scratch evidence passes all seven and reverting only `Ok(max)` to `Ok(n)` produces three failures. That record remains authoritative for the shared 0.6.0 correction.
- For this 0.7.0 package, under its own `Cargo.lock` (SHA256 `72cc12224efd7fee5c90a851b6795d91b5063ae7469cd5511e1cee9a16bc9cca`), the existing seven tests passed separately with default features via `cargo test --offline --locked --lib io_buffer_tests` and with matching Host features via `cargo test --offline --locked --lib --features vendored io_buffer_tests` (7 passed, 0 failed each; `default` + `vendored` active, `dimpl` and `fips140` absent; Rust 1.94.1, empty `RUSTFLAGS`).
- `io_buffer_tests` exercise only the pure-Rust `IoBuffer`. The vendored run built static `libssl`/`libcrypto` from `openssl-src` and confirmed them through build output and link directives, but the test executable contained no OpenSSL C symbols, so no C symbols were exercised.
- Host integration was checked locally from a Git checkout in `template/tools/pvf-validation`: `cargo check --offline --locked -p deos-pvf-validation` exited 0, selected `str0m-openssl 0.7.0` through the path patch, and left `Cargo.lock` unchanged. The active patch now points to `../../vendor/str0m-openssl-0.7.0`. This is a local Cargo check only, not worker execution, worker qualification, or canonical acceptance.
- Upstream 0.7.0 changes its public trait surface and dependencies relative to 0.6.0; package all-target Clippy/format and any worker/artifact acceptance remain separate required gates before relying on this vendored source.
- Source-level comparison confirms exactly one modified archived source file (`src/dtls_ossl.rs`), the manifest-only standalone `[workspace]` header, the added license notice and this note. No claim is made about compiled behavior, exploitability or network reachability beyond the recorded trait semantics.

## Consumption boundary and retirement

- This shared vendor source is selected only by the isolated PVF host's `[patch.crates-io]` entry in `template/tools/pvf-validation/Cargo.toml`. It is not patched or consumed by the runtime workspace, and it changes no Host lock, release or version by itself.
- Retire this package when a compatible published `str0m-openssl` release contains the corrected `IoBuffer::read` behavior or otherwise resolves the defect and the selected host lock can resolve that release. Remove the `str0m-openssl` path entry from `template/tools/pvf-validation/Cargo.toml`, delete the `template/vendor/str0m-openssl-0.7.0` directory, and update the `template/vendor/README.md` index and release-assurance inventory together.
- Also retire it if the host no longer resolves `str0m-openssl` through its dependency graph, using the same patch-removal and inventory cleanup. Before retirement, verify the replacement source retains the corrected read semantics and its regression coverage; do not delete the only evidence of the defect while a selected version still contains it.
