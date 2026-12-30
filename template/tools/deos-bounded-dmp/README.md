# deos-bounded-dmp: relay DMP formation

This is the source overlay and native conformance check for the controlled fresh-genesis relay qualification target. It is not a stock `rococo-local` preset, a launchable ChainSpec or a DEOS parachain runtime patch. Destination para 2000 has independent limits: each body must contain 1–105,467 bytes of encoded DMP payload and at most 33 bodies may remain pending. A tighter host configuration still applies. Source selection alone establishes neither the profile's Wasm/genesis identity nor the joint DEOS system reserve.
Unqualified commands retain their pinned 2609 guest and native profile. Select the current source by generation. The 2611 checks and guest measurements below are historical controls.

## SDK 2612 source profile

The [selector](_profile.sh) verifies the published `polkadot-runtime-parachains 32.0.0` and `rococo-runtime 43.0.0` archives. Both name the `polkadot-stable2612` commit `a0a6e984…` and report dirty publication metadata. The four formation inputs and the HRMP benchmark input match the preceding patch bases byte for byte. Rococo's `src/lib.rs` matches the new tag at spec version `1_027_001`. Only the historical derivation adjusts that field. Use the same [sender](tests/signed_sender.rs) and [wire expectations](../../runtime/src/tests/production_block_replay/parent_dmp/relay_wire.rs) for both profiles.

From this directory, supply `CACHE_DIR` containing the two published archives, an offline `CARGO_HOME` populated for the selected graphs, Rust 1.94.1 and separate empty output locations. A fresh stage path must not already exist. The source probe needs no Cargo cache beyond the patch input. The lock probe also verifies the Rococo seed and derived graph.

```bash
export RUST_MIN_STACK=16777216 CARGO_NET_OFFLINE=true
./check-native.sh --check-2612-source "$CACHE_DIR"
./check-native.sh --check-2612-lock "$CACHE_DIR"
./check-native.sh --check-2612-native "$CACHE_DIR"
./check-native.sh --check-2612-hrmp-benchmarks "$CACHE_DIR"
./check-wasm-build.sh --check-2612-producer "$CACHE_DIR" "$ORDINARY"
./check-wasm-build.sh --check-2612-producer --hrmp-benchmarks "$CACHE_DIR" "$HRMP"
./check-wasm-body.sh --check-2612-host "$HOST"
```

The [native harness](native-check-2612.toml) and the [producer](wasm-producer-2612.toml) each resolve 575 packages. Their SHA-256 lock digests begin `2c15a8c9…` and `317cb31c…` respectively. The producer route stages the ordinary and HRMP inputs without building a guest. The [body host](wasm-call-2612.toml) derives an independent 518-package lock (`b36db952…`) from the workspace lock. It shares the reviewed notification index and open-step event definitions. The host route checks metadata and lock identity only. A 2612 guest, its raw genesis, physical costs and operator acceptance remain separate gates.

**Native HRMP watermark control (2612 only).** The [availability test](formation_checks.rs) calls `ParachainHost_check_validation_outputs` with two processed DMP messages and an empty HRMP digest. At relay parent 1 the API rejects 0 and accepts 1. At height 3, two availability votes leave the receipt pending and the watermark absent. The API rejects 1 and accepts 3. The third vote enacts the prepared receipt at height 4 and records 1. At height 5 the API accepts both the retained 1 and the current 5, rejects 0 and 2, and leaves the storage root unchanged after every call. This exercises native relay inclusion with a prepared receipt. It does not include a DEOS guest block.

## Relay changes

`formation.patch` applies to the pinned SDK `9448fe4f252936d241b8d2663506813b884f94f3` in a separate clean checkout (`git apply --unidiff-zero --check` first). The three input files match the published `polkadot-runtime-parachains 30.0.0` crate byte for byte. Never apply the patch to an arbitrary SDK revision; the zero-context patch requires exact base files. The native route verifies the source archive before applying it.

- Ordinary DMP validation and final enqueue share the size/depth check before any queue or MQC write. Depth uses the existing per-destination queue length. No second stored counter, queue or head is added. Low-level append helpers are private to the DMP module family; legacy page import and benchmark setup are not admitted ingress on the fresh production profile.
- Direct enqueue, the Root XCM wrapper and the actual `WithUniqueTopic` child router all end in DMP. Router validation is not a reservation: delivery rechecks current capacity.
- HRMP open, accept and close now propagate a failed required notification for the controlled destination. Each lifecycle helper is transactional so refusal cannot leave a deposit, channel request, queue or orphaned MQC change. Outer dispatch must still roll back earlier work in a compound call. The diagnostics below do not qualify production weights for transactional execution.

The default profile above remains the 2609 route (`rococo-runtime 40.0.0`, `polkadot-runtime-parachains 30.0.0`). `formation-2611.patch` is a separate source-only overlay for the published 2611 crate `polkadot-runtime-parachains 31.0.0`; it does not replace `formation.patch`, change `native-check.toml`, the native lock or any guest pin. Its DMP hunks keep the same bounded-destination semantics. Its HRMP hunks are re-authored for the deposit-aware flow: `NotificationNotQueued` is appended without shifting existing error indices; bounded-destination refusal propagates through `send_to_para` into both `finish_*` helpers and `close_channel`; success events follow successful delivery; and all four `resume` `finish_*` call sites in `hrmp/deposits.rs` propagate the `Result`. `set_deposit` and `resume` stay transactional; the deferred `on_deposit_set` compensation (`release_deposits` and `DepositReturned`) remains outside a failing `resume`, and the deposit provider is unchanged.

## Run the native check

From the repository root, with the Cargo registry archives and resolved graph cached:

```bash
CARGO_TARGET_DIR="$PWD/template/target" CARGO_BUILD_JOBS=6 \
  template/tools/deos-bounded-dmp/check-native.sh \
  "$HOME/.cargo/registry/cache/index.crates.io-1949cf8c6b5b557f"
```

The script unpacks verified source in a temporary directory, derives the native harness lock from the shipped `rococo-runtime 40.0.0` lock and checks its exact digest before testing. An unavailable or different lock is not accepted. The subject is the patched native `rococo_runtime::Runtime` with its real DMP, HRMP, XCM router and sudo dispatch, in test externalities. The participating paras are prepared; the controlled DMP queue starts empty. Most controls pin the destination XCM versions. The direct-helper control leaves para 2000 unknown, and the bidirectional system-channel control leaves both versions unknown. No joint block or network is started.

| Path | Positive and negative controls |
| --- | --- |
| Direct, sudo, child router | A 105,467-byte body succeeds on empty and in slot 33. A 105,468-byte body is refused twice on empty. A 34th valid body is refused; freeing one slot admits the same body exactly once. |
| XCM discovery under DMP pressure | With a safe default version and two unknown destinations, ordinary traffic ranks full para 2000 first. Check each local notifier and query, both DMQs and the next query ID. After slot release, distinguish an idle hook from fresh demand; decode the actual `SubscribeVersion` and trailing topic on each successful send. |
| Candidate processed count | Dispatch `ParachainHost_check_validation_outputs` on the native runtime with otherwise fixed commitments. At depths 0, 1, 32 and 33 compare every count 0–34 plus `u32::MAX` with the eligible range. An empty peer cannot acknowledge para 2000’s queue. Check the state root after every answer. |
| Availability and enactment | Back a count of two through `ParaInherent::enter`. A signature from the wrong validator group must return `InvalidBacking` without changing storage; a correctly signed retry creates one pending receipt without advancing DMP. Send two availability votes, then the third. Before the threshold the queue and para head must not change; after it only the first two bodies may be removed. Preserve the later arrival and MQC, and do not prune again in an empty inherent. |
| Previously validated router ticket | Validation at depth 32, fill the last slot, refusal at delivery, free one slot and retry with the same message. |
| System notifications: open, accept, close | Use the actual fixed-format notification, not artificial padding. At full depth the enclosing transition fails. After freeing a slot the exact notification lands in slot 33. Repeating the committed transition cannot append a duplicate. |
| Direct HRMP open/accept helpers, unknown destination version | With no outer dispatch transaction, full-depth `NotificationNotQueued` must restore the whole state root, including the version-discovery write. Retry after freeing one slot must commit the exact notification and one discovery count; a duplicate transition must change neither. |
| Original HRMP request-list witness | Commit 63 real pending requests in a V1 trie, then record just the next paid native helper call. The original 505-byte list appears in `open` proofs whether the notice commits or is refused, but not in `accept` proofs. Verify exact request-list bytes, deposit and whole-root rollback separately from proof recording. |
| Pending HRMP request lifecycle | Under per-para limits of one, two senders can have pending requests to the same recipient. The manager witness must cover both before processing. A confirmed request installs its channel, while an unconfirmed request survives processing unchanged and frees its slot only when cancelled in the fixture. |
| Bidirectional `establish_channel_with_system` | A single free slot at para 2000 cannot fund both required notifications. The late refusal must roll back both directions and version discovery. With two free slots, check both ordered notifications and MQC links per destination, one discovery increment per send, and both channels after open processing. |
| Manager `force_open_hrmp_channel` replacement | Compare a system peer and two non-system paras with funded deposits. Full-DMP refusal after cancellation and re-init restores the original request, both reserves, queue histories and root. Retry with one free slot; both notifications and the installed channel carry the replacement terms and the deposits are held once. |
| Compound sudo channel establishment | The second notification meets a full controlled queue. Refusal must restore both histories and all lifecycle state. Retry appends one expected message and one hash-chain link at each destination. |

The DMP history controls compare ordered bodies, MQC head and the V1 state root on refusal. On success they compare the complete ordered queue and independently compute the next MQC from the old head, relay height and body hash. The processed-count query uses messages eligible at the current relay parent. Its boolean result neither acknowledges delivery nor removes a page. The formation/retry tests free one slot using the page-pruning primitive. In the backing/availability test, the scheduler assigns coretime and the relay supplies persisted validation data. The inherent creates the pending receipt from the two group signatures, then enacts it at the availability threshold. The test prepares validator keys/groups and synthetic headers and commitments; it neither runs a PVF nor demonstrates parachain custody or live relay ancestry.

### Source-only 2611 check

`check-native.sh --check-2611-source CACHE_DIR` is an opt-in source-only mode, incompatible with `--hrmp-benchmarks`, and does not use the default 2609 profile. It verifies the cached published `polkadot-runtime-parachains-31.0.0.crate` (`9bdfeb431e5083c4e1c6f668be82985b39b65d6e40e9d6c4b8fca6d95933d00a`) and `formation-2611.patch` (`3afc644d3ba3edd53898a0975ce05440e2c42748c3cc0887199e3a29784c977b`), unpacks the crate into a disposable temporary directory, verifies four pre-apply file hashes, runs `git apply --check --unidiff-zero --whitespace=error`, applies the patch and verifies four post-apply hashes. It requires only Bash, git, sha256sum and tar; runs no Cargo, build, test or network.

| File under `polkadot/runtime/parachains/src` | Pre-apply SHA-256 | Post-apply SHA-256 |
| --- | --- | --- |
| `dmp.rs` | `678f535789344a3ee7497d574b4a8b1b08bff9b33fefd5cbcc97bc6560cd5b71` | `cb1ee98cde6629ff9b6ef0ee7089c84369c2f040e9323ecb05cba10dbac75b7a` |
| `hrmp.rs` | `56ea7e269dc7df068fba56424049d9c7592361262b5ffcebf89470b68f41c92d` | `88a72dac19e17c5796ef44ce8d790b979e1c980a76f48f2e17147d82c76108a6` |
| `hrmp/deposits.rs` | `1e1b77adeb784d76695f55b0748dfbd43418dbef3758ecd6c53a178d0938cf9e` | `48cd42c3ffdc94ed5ef9f06baf16f901040dcbc31028364abe46a271115f97d9` |
| `dmp/inbound_downward_queue.rs` | `b91e831d36cfbf7cb98a2af6b5f6ecf1dcc5125224dbabaabf33b97691f4f456` | `7022ce9b38cfbd4ef7851749be75ddea0a40f525161833536a9adfc41ddc6f2f` |

Passing `--check-2611-source` establishes only exact source patch applicability to the published 31.0.0 crate; it derives no lock and runs no Cargo. Passing `--check-2611-lock` adds only the lock-only derivation below; neither mode is a test runner. Passing `--check-2611-native` adds the staged 2611 native suite and Clippy described below; passing `--check-2611-hrmp-benchmarks` adds the staged 2611 HRMP benchmark fixture suite and Clippy with `rococo-runtime/runtime-benchmarks`. None of the four modes measures Weight, builds Wasm or establishes live relay qualification. The default `check-native.sh` still derives and verifies the 2609 lock and runs its 12 tests and locked Clippy; the derived 2611 lock is checked only in a disposable directory and no 2611 harness lock is committed. Actual 2611 Rococo binds `DepositProvider = Hrmp`, whose transactional `try_set_deposit` always returns `Applied`, so immediate notification-refusal rollback is reachable on real Rococo; deferred `Pending`/`OnDepositSet` compensation (`DepositRefused`/`DepositReturned`) is only covered by the SDK `MockDepositProvider` tests, is mock-only and is not live Rococo coverage. P29-03 remains NO-GO.

### Lock-only 2611 derivation check

`check-native.sh --check-2611-lock CACHE_DIR` is a separate opt-in lock-only mode, incompatible with `--hrmp-benchmarks`, that reuses `--check-2611-source` and does not use or switch the default 2609 profile. The positional `CACHE_DIR` supplies the published `.crate` archives; `cargo update --offline --workspace` needs an isolated `CARGO_HOME` containing the crates.io registry index (and extracted sources) separate from that archive directory. The route verifies the cached published `rococo-runtime-41.0.0.crate` (`f7763b6d812a4d9e4c1ef8bead8e93248bba2885990b4ca2efa6f08fa07d0ca8`), extracts its `Cargo.lock` (`44521346fe0c1543e8574f4c66d97d112b5d8310db3ab82bd97d33a30a0a6a71`), preseeds the root `rococo-runtime` 41.0.0 `source` and `checksum` registry identity (preseed lock `ab1f8671c7fb549e3efc84f94fa6e8200b1119f42f031f18992567f3a0b34e70`), copies `native-check-2611.toml`, `formation_checks.rs`, `signed_sender.rs` and the [shared Parent DMP payloads](../../runtime/src/tests/production_block_replay/parent_dmp/relay_wire.rs) from the full checkout, and runs `cargo +1.94.1 update --offline --workspace`. It verifies the derived lock SHA-256 `422716ecc8b77b3a86ea5809a6663467c5e51ea6beda0e74f736a31e6cfd8541`, exactly 559 packages and `pallet-recovery` version `51.0.0`. It requires Rust 1.94.1, Bash, git, sha256sum, tar and the isolated registry index; it runs no network, full metadata, graph validation, compilation or tests. The positional archive cache lacks `pallet-recovery-51.0.0.crate`; when that crate is separately supplied and checksum-verified, offline locked metadata resolves the derived 559-node graph. It grants no approval and performs no legacy/default profile switch.

### Native 2611 check

`check-native.sh --check-2611-native CACHE_DIR` is a separate opt-in native mode, incompatible with `--hrmp-benchmarks` and the other opt-in modes, that reuses `--check-2611-lock` and does not use or switch the default 2609 profile. After source verification and lock derivation it rechecks the derived lock SHA-256 `422716ecc8b77b3a86ea5809a6663467c5e51ea6beda0e74f736a31e6cfd8541`, runs `cargo +1.94.1 test --locked --offline --test bounded_dmp -- --test-threads=1` against the unchanged shipped `formation_checks.rs` (12 tests) and `--test signed_sender` against `signed_sender.rs` (funded split transfer and claim-retry wire comparison), requiring exact `test result: ok` summaries and passing lines for both suites and exact names for the sender tests, then runs `cargo +1.94.1 clippy --locked --offline --all-targets -- -D warnings`.

The positional `CACHE_DIR` supplies the published `.crate` archives (`polkadot-runtime-parachains-31.0.0.crate` and `rococo-runtime-41.0.0.crate`) for hash verification; it is not the Cargo home and does not supply the full locked graph. Export a separate offline `CARGO_HOME` containing the crates.io registry index and cached/extracted sources that resolve the derived 559-package lock offline, including `pallet-recovery 51.0.0` (which the positional archive cache used by the source/lock checks lacked). Cargo runs with `--offline` and `CARGO_NET_OFFLINE=true`; no network, node, Wasm or ChainSpec is used. The route needs Bash, git, sha256sum, tar and Rust 1.94.1; it writes build outputs inside the disposable temporary workspace unless `CARGO_TARGET_DIR` is set, removes that workspace on exit, and commits no 2611 lock or profile change.

A recorded route run with a populated offline `CARGO_HOME` exited 0: 12 formation and two sender checks passed, Clippy finished, and the derived lock digest stayed unchanged. An earlier attempt in this environment failed with a `staging-xcm` compiler stack overflow; the retry with `RUST_MIN_STACK=16777216` exited 0. This records the environment without claiming that the variable caused the pass.

The [retry check](tests/signed_sender.rs) runs in fresh state with and without the pinned final `SetTopic`. It checks the signed and Root `send` events against the submitted program, then checks the actual queue bytes against the expected origin and topic. Direct enqueue accepts Root and refuses a signed origin. See the [wire and authority comparison](../../../docs/deos/actors.integration.en.md#parent-claim-retry-authority).

For a separate negative control, run `check-native.sh --check-2612-split-refusal CACHE_DIR` with the same offline inputs. When `CARGO_TARGET_DIR` is set, this mode uses its `split-refusal/` subdirectory. Concurrent runs sharing baseline artifacts selected a two-test sender binary for the refusal suite; the exact test-count check rejected that run. After ordinary lock verification the temporary workspace applies [an append-only refusal check](split-refusal.patch) and stages [the detector](split_refusal.rs) with the two pure Parent predicates from [DEOS](../../runtime/src/configs/xcm_config/queue.rs). This mode runs all 12 formation tests and [one dedicated sender test](tests/split_refusal.rs), not the two baseline sender tests that require successful split delivery. Run `--check-2612-native` separately for the positive control. Neither the normal profile nor the Wasm producer applies the refusal overlay. It deliberately denies even the funded split; it is not an admission solution.

`check-native.sh --check-2612-split-funded CACHE_DIR` layers a [diagnostic dispatchable](split-funded.patch) and [fixed settlement](split_funded.rs) over the refusal profile in a separate `split-funded/` target. It extracts the verified Rococo archive, replaces only that registry entry with the local source in the derived lock and runs locked offline. It requires the 12 formation checks, the ordinary refusal test and six [signed operation tests](tests/split_funded.rs). The installation control keeps the known XCM version and sender funding fixed. Only direct para genesis with the selected synthetic head and code can arm the allocation. Compare missing, Root-only, mismatched, rebuilt and rolled-back setups. These bytes are not a DEOS registration. Only the subsequent transfer is signed.

The funded patch also arms para 2000 in the staged native formation checks. The availability test uses the [native Aura-sealed credit header](../../runtime/src/tests/production_block_replay/parent_dmp/credited_head.rs) as opaque candidate output. Pair it with the runtime test `same_root_use_survives_handoff_and_commits_only_with_credit`; that replay verifies the sealed path from native genesis through block 5. The relay test alone does not verify destination state or ancestry. It forks at two votes. Compare a third vote with a no-vote block followed by Root installing identical head bytes. After enactment, a second rolled-back Root branch writes the same head and restores the execution context. Compare the pending receipt, exact inclusion event, stored head and DMP prefix, not just head equality. Separate controls exercise replacement through Paras and Registrar. The code-change control compares immediate replacement, application of a Root-authorized hash and a scheduled upgrade using trusted synthetic bytes and isolated Initializer hooks. The unused-allocation control uses Root to schedule cleanup and then onboarding with the same ParaId, head and code. It supplies session indices directly to exercise buffered Initializer finalization. A separate control checks cleanup refusal with a synthetic pending marker and a signed committed use, including after direct queue-prefix removal. This profile has no release operation. This is not a full relay session rotation, DEOS execution, PVF validation, a signed manager or economic disposition.

No caller supplies a program, beneficiary, transfer implementation or routing ticket. One fixed allocation records its consumed MQC link independently of queue depth. The competing-send test temporarily relocates queue pages to force index exhaustion, then restores their indices; neither action is a relay recovery operation. The fixed signer, genesis allocation and illustrative Weight are test conditions, not grant authentication, a production price or an upgrade proposal. Neither overlay enters the producer.

The sender tests check the actual queued 109-byte funded transfer and 93-byte Root retry against the same `relay_wire.rs` that the [destination test](../../runtime/src/tests/production_block_replay/parent_dmp.rs) imports. The native relay and destination run independently. Matching payloads do not establish a common relay history, transport or beneficiary entitlement.

### HRMP benchmark 2611 check

`check-native.sh --check-2611-hrmp-benchmarks CACHE_DIR` is a separate opt-in fixture mode, incompatible with `--hrmp-benchmarks` and the other opt-in modes, that reuses `--check-2611-lock` and does not use or switch the default 2609 profile. It shares the source and lock derivation and rechecks the derived lock SHA-256 `422716ecc8b77b3a86ea5809a6663467c5e51ea6beda0e74f736a31e6cfd8541` before staging the HRMP benchmark overlay with exact pre- and post-apply hashes, zero-context `git apply --check --unidiff-zero --whitespace=error`, and exact copied-file hashes for `direct_notification.rs` and `formation_checks.rs`. It then runs `cargo +1.94.1 test --locked --offline --features rococo-runtime/runtime-benchmarks --test bounded_dmp -- --test-threads=1`, requiring exactly one `test result: ok. 5 passed; 0 failed; 0 ignored; ... 0 filtered out` summary and exactly the five named passing tests `non_system_reservation_and_rollback`, `open_last_slot`, `open_full`, `accept_last_slot` and `accept_full`, followed by `cargo +1.94.1 clippy --locked --offline --features rococo-runtime/runtime-benchmarks --all-targets -- -D warnings`. Like the native mode, it needs Rust 1.94.1 and a separate offline `CARGO_HOME` resolving the derived 559-package graph, runs no network, node, Wasm or ChainSpec, writes build outputs inside its disposable workspace unless `CARGO_TARGET_DIR` is set, removes that workspace on exit, and commits no 2611 lock or profile change. The recorded CLI route on offline archive cache `/tmp/deos-cargo-net/registry/cache/index.crates.io-1949cf8c6b5b557f` exited 0: 5/5 tests passed in 6.44 s and Clippy finished in 20.24 s, with the derived lock digest unchanged. This mode establishes only the staged 2611 HRMP benchmark fixtures and lint; it records no measured weights, builds no benchmark Wasm, runs no genesis and qualifies no relay.

### Stage a 2611 Wasm producer (no build)

```bash
check-wasm-build.sh --check-2611-producer [--hrmp-benchmarks] CARGO_REGISTRY_ARCHIVES NEW_STAGE_DIRECTORY
```

Run the script from this directory with Rust 1.94.1 and a separate populated offline `CARGO_HOME`. Both variants retain a new stage directory and leave the default 2609 route and pins alone. They verify the Rococo and parachains archives, the formation patch, its pre/post file hashes and the preseed lock as above. The ordinary stage applies only the formation patch; `--hrmp-benchmarks` additionally checks and applies the HRMP benchmark patch and verifies the copied notification fixture bytes.

The stage uses [`wasm-producer-2611.toml`](wasm-producer-2611.toml) for the unpublished root package `deos-relay-wasm-producer`, with default-feature `rococo-runtime = "=41.0.0"` and the patched parachains path dependency. It derives the producer lock with `cargo +1.94.1 update --offline --workspace`, runs full locked offline metadata (selecting `rococo-runtime/runtime-benchmarks` only in the benchmark variant), and rechecks the producer lock SHA-256 `1bffbf350ab791974bc9a23aaeb2620ada6f22bb471d67200729570ee9ad6709`. The native fixture lock is not interchangeable. Metadata success means Cargo resolved that feature-selected graph offline against the verified lock; it is not an independent byte audit of the manifest or every cached dependency. The explicit archive, patch and staged-file checks cover their named inputs. Neither variant compiles or tests anything, needs a Wasm target, or verifies a guest artifact.

For a separate native type check after staging, run from the repository root with the isolated offline Cargo home, Rust 1.94.1, `CARGO_NET_OFFLINE=true`, `RUST_MIN_STACK=16777216`, and an external target directory. Set `ORDINARY` and `HRMP` to the respective absolute stage directories.

```bash
SKIP_WASM_BUILD=1 ./scripts/ci-local.sh --only check --package rococo-runtime --manifest-path "$ORDINARY/Cargo.toml" --default-features
SKIP_WASM_BUILD=1 ./scripts/ci-local.sh --only check --package deos-relay-wasm-producer --manifest-path "$HRMP/Cargo.toml" --features rococo-runtime/runtime-benchmarks
```

Both checks passed with the same producer lock. Cargo fingerprints for the staged Rococo source included `runtime-benchmarks` only in the HRMP variant. Neither check builds or requalifies the guest binaries described below.

### Diagnostic ordinary 2611 Wasm build

These earlier scratch builds ran separately from staging, with the formation-only overlay and the same producer lock. The scratch manifest matches the checked-in producer manifest (SHA-256 `ab78392e285b6047976481be62879aeec2b57900f2557f7e6ccb61a08968aec6`).

The four runs used Linux x86_64, Rust/Cargo 1.94.1 with `wasm32v1-none`, SDK `substrate-wasm-builder 36.0.0`, Clang 23.1.6 and an isolated populated offline Cargo home. Run `cargo +1.94.1 build --offline --locked --release -p rococo-runtime` with `CARGO_NET_OFFLINE=true`, `CARGO_INCREMENTAL=0`, empty `RUSTFLAGS`, no encoded rustflags or Wasm skip/output/build-argument overrides, `RUST_MIN_STACK=16777216`, and a fresh `CARGO_TARGET_DIR`. Set `WASM_BUILD_TYPE=production`, `WASM_BUILD_TOOLCHAIN=1.94.1`, and both `WASM_BUILD_WORKSPACE_HINT` and `FORCE_WASM_BUILD` to the visible producer root. The Wasm remap flags mapped the visible producer, Cargo home and Rustup roots to `/deos/relay-build`, `/deos/cargo` and `/deos/rustup`, respectively; target-specific Cargo rustflags for `wasm32v1-none` and `wasm32-unknown-unknown` remapped the producer root as well.

All four builds exited zero. Outputs are under each target's `release/wbuild/rococo-runtime/`. The SDK's generated `WASM_BINARY` include selects `rococo_runtime.compact.compressed.wasm`; the separate `fast_runtime_binary.rs.compact.compressed.wasm` is not that artifact. The final generated workspace manifest reflects the later fast pass; it is not evidence that the ordinary guest used `fast-runtime`.

| Source visible to Cargo | Fresh target | Ordinary compressed SHA-256 |
| --- | --- | --- |
| `producer-only` | `target` | `6314cba38e98bbc33200b889b57701546f25bc48a4d0533a68e425cd030c1a53` |
| `producer-repeat` (separate equivalent source at a new path) | `target-repeat` | `9a55fa8b17c12cf5a72ed5919bb72582bf21245f923491e7fc43a3facce3e936` |
| `producer-only` (target-only control) | `target-control` | Matches first |
| `producer-repeat` bound read-only over `producer-only` in an isolated mount namespace | `target-fixed` | Matches first |

The first run and both fixed-visible-source controls also matched the raw Wasm SHA-256 `41c94364176f74a634c770bb99281b117dd5d7d181a1c70faa57318a42be00f7` and compact uncompressed SHA-256 `636c812b9a4315f62a9cc478883716d6eeff16a4500c788f5018b72e66074f85`. The exact shared visible source coordinate was `/var/tmp/relay2611-wasm-feas.vRkAga/producer-only`; it identifies this observation, not a required installation path. Moving the visible source changed the bytes despite path remaps; changing only the target did not in these runs. This does not isolate a compiler mechanism or establish relocation-independent reproduction.

### Diagnostic benchmark-enabled 2611 Wasm build

The separate `relay2611-benchmark-first` run mounted `producer-benchmark` read-only at the same visible `producer-only` path, used both overlays and the same producer lock, and built from the **producer root** with `cargo +1.94.1 build --offline --locked --release --features rococo-runtime/runtime-benchmarks` (no `-p rococo-runtime`). Cargo reported completion in 14m 07s. Under `/var/tmp/relay2611-wasm-feas.vRkAga/target-benchmark/release/wbuild/rococo-runtime/`, the ordinary (non-fast) **benchmark-enabled** `rococo_runtime.compact.compressed.wasm` is 6,388,671 B, SHA-256 `bfb00fdb385888a192a1fddab00a122d7d99e9e3f9f94bd28c3163dccfe881c9`. The separate fast output is 6,389,232 B, SHA-256 `064edcfbd525c668a8ca6e3f8923f84859353814246bc8e48e23d35067892699`; neither is the ordinary default-feature artifact above. This records a build and artifact identity only, not a reproducibility result, measured HRMP Weight, exact-guest execution, genesis evidence, or relay qualification.

The builds above predate source alignment. Both producer modes now extract the verified Rococo crate locally and check the original and revised `src/lib.rs` digests. Only `spec_version` changes to 1,026,001, matching Git revision `ab6dc25243abd566abec27f3024e80b104759edc` (file SHA-256 `d8e06d707f4694bce306140fce9f914edc3437906d659158f87f546cc1fd35c9`); the registry manifest and native fixtures are not replaced with the Git workspace. The earlier ordinary guest is a negative control: before repinning, only `System.LastRuntimeUpgrade` differed (1,026,000 vs 1,026,001). No storage normalization is permitted.

The aligned benchmark build used the repository-staged HRMP variant at the same visible path and the producer-root feature command above. The SDK non-fast include selects `rococo_runtime.compact.compressed.wasm` (6,388,903 B, SHA-256 `b6b5fb4b388ea52d2489f0e729922e4d55d24f97160ec67593a43fb44c3d6491`). Its payload matches the compact Wasm (16,082,697 B, 99 exports including both Benchmark APIs). Guest dep-info names the local Rococo source and both HRMP overlay files. The nested lock matches the earlier benchmark lock (`db24335f207625230341bc3dd8624a99a01dd595f909cece3f0e6c82ef4c5ebd`); neither the earlier guest nor the new fast output is accepted. This is a single build, not a reproduction result.

## Diagnostic Wasm and raw genesis

The aligned ordinary guest (1,795,064 B, SHA-256 `4ed9c3b798889942cf158ced6e12f3d1b3830a26cc640c934cac88319e404ca8`) matched all 144 non-code entries of the stock 2611 control, with empty child storage and no pending DMP. Raw file SHA-256: `1e41fb09f9857277af1951be50b7598ee97df65cea312cda9c827016f222d4a2`. A fresh target using the repository-staged ordinary source mounted at the same visible `producer-only` path reproduced the raw, compact and compact-compressed Wasm, nested lock and exported raw ChainSpec byte for byte. Both builds used the same host and offline cache. This does not establish relocation independence or reproduce the benchmark variant.

For the historical guest and HRMP benchmark commands below, export `DEOS_BINARY_DIR` as an absolute path to a separate stock `polkadot-stable2609-2` directory outside the checkout's default `bin/`. Use `scripts/01-download-binaries.sh --legacy-2609-2` from the repository root to provision that directory if needed. The checkers verify the pinned relay CLI or bencher without downloading; the default stock 2611 bundle is not interchangeable.

To test a clean rebuild, run `check-wasm-build.sh CARGO_REGISTRY_ARCHIVES NEW_BUILD_DIRECTORY` with the same offline Cargo inputs as the native route, Rust 1.94.1 and the installed `wasm32v1-none` target. Use a new directory outside the checkout; it retains staged sources, logs and target on success or failure. Native and guest checks share source archive, patched-file and lock verification. The build check requires the ordinary SDK include path, a separate fast output, guest dep-info for all three patched files and the original ordinary bytes' SHA-256. A successful Cargo exit with different bytes is a failed reproduction, not a new pin.

`check-wasm-genesis.sh --legacy-2609-2 CANDIDATE_WASM NEW_OUTPUT_DIRECTORY` checks the ordinary compact-compressed guest built from overlay source at `34194142`. It verifies the pinned relay CLI, applies the reference scheduler setting to the exported Rococo-local genesis **input**, selects the candidate code before genesis construction, and exports raw storage. It never substitutes `:code` in a raw result. A second export with the stock code and the same state inputs controls for changes outside `:code`. The output is a diagnostic raw relay spec plus a receipt; its file hash is not a trie root or a genesis block hash.

For the separate 2611 diagnostic, use `check-wasm-genesis.sh --diagnostic-2611 RELAY_CLI CANDIDATE_WASM NEW_OUTPUT_DIRECTORY`. This route takes explicit files, verifies the pinned Linux x86_64 stock 2611 CLI and the exact ordinary 2611 guest, and does not use `DEOS_BINARY_DIR` or the downloader. It checks raw genesis only.

Run `check-wasm-formation.sh --diagnostic-2611 [--discovery-width] RELAY_CLI CANDIDATE_WASM` with the same pinned inputs. The ordinary controls verified 33 preopens from para 2000 and 34 from para 2001; the 34th from 2000 trapped in guest genesis with no raw export, not a typed dispatch error. The width controls verified 100 ordered V5 discovery entries with 100 and 102 notice pages respectively. These synthetic genesis cases establish neither block replay nor measured Weight or relay qualification.

The observed ordinary guest (1,783,457 B) has SHA-256 `e891b57f255ea3643c24317bdf636deb34c91ebd4e4ee0c398de51eaf5639461`. The distinct SDK fast guest (`87e6f9d323d3d7822fd4f7ca6c501ab352c5387c7662d556ba3e934a132246a9`) is rejected. Two exports gave identical raw file SHA-256 `8f4172efc5e96b1dd085ffa671cb549697ceb59943bb51059680a6c584ff42a2`, exact candidate code bytes, all 144 non-code keys/values equal to the control, no child storage and no DMP queue or pages. Para 2000 has no relay head in this base state. This is not a runtime-owned onboarding preset.

Build identity: Rust/Cargo 1.94.1, the native harness lock and verified staged overlay above, SDK `substrate-wasm-builder 35.0.0`, offline outer release build of `rococo-runtime 40.0.0` with its ordinary default features and `WASM_BUILD_TYPE=production` for the guest (not `on-chain-release-build`). The SDK workspace hint pointed to the staged lock and manifest. The ordinary and fast build-script includes select distinct files. Guest `wasm32v1-none/production` dep-info resolves all three changed parachains source files to the staged crate, and the ordinary Rococo fingerprint depends on that crate without the fast feature. The final generated wrapper manifest is reused for the fast pass: do not infer ordinary-guest features from that file alone. The authoring machine's Cargo config supplied a native-only rpath to the builder's dummy Wasm link; a target-specific Wasm Cargo rustflag kept it out without modifying that config. The clean-build comparison below tests this path layout, not arbitrary developer environments.

**Clean rebuild at a different path: failed byte comparison.** Cargo completed; archive, patched-file, lock, guest dep-info and SDK include checks passed. The ordinary compressed file was 1,783,819 B, SHA-256 `0c0217a80e367831f355bcbf14921c676cbdb0407651670d2401968780717a23`. The two inner locks matched. Before compression the code section changed from 8,149,745 to 8,149,759 B and data from 679,640 to 679,576 B. The runtime version section matched; the same 20 API ID/version records occurred in a different order. Neither compression nor stripping names alone explains the mismatch. The path dependency's Cargo fingerprint and the source path in its remap flag differed. This is a hypothesis about the cause, not proof of semantic equivalence or grounds to rebind genesis.

**Clean rebuild at the original visible path: passed.** The same build script ran in a Linux mount namespace with an empty, separately backed cache mounted at the original location. The fresh target contained separate files byte-identical to the originals: ordinary compact and compact-compressed guest, fast compact-compressed guest, and inner lock. Exporting raw genesis again from the rebuilt ordinary guest reproduced the raw file above. This qualifies the diagnostic build at the recorded paths with the same tools and offline registry; it does not certify relocation or identify which compiler input produced the earlier divergence.

To repeat the path control on the original host layout, run from the checkout root. The path passed as the last argument below must be absent **inside the namespace**; do not remove or reuse the original build directory. The outputs persist under the new backing directory.

```bash
backing=$(mktemp -d "$HOME/.cache/deos-same-path-parent.XXXXXX")
CARGO_BUILD_JOBS=6 bwrap --ro-bind / / --dev-bind /dev /dev --proc /proc --tmpfs /tmp \
  --bind "$backing" /home/llb/.cache --chdir /tmp -- \
  "$PWD/template/tools/deos-bounded-dmp/check-wasm-build.sh" \
  /home/llb/.cargo/registry/cache/index.crates.io-1949cf8c6b5b557f \
  /home/llb/.cache/deos-bounded-relay-wasm.M1071A
```

## Exact guest: HRMP preopens at genesis

Run `check-wasm-formation.sh --legacy-2609-2 CANDIDATE_WASM` with the same verified relay CLI. It calls the guest's genesis builder with synthetic one-byte heads and validation codes, not the DEOS para guest. The fixture raises the outbound channel limit to 34 and sets the host body ceiling to 512 KiB (stock depth 64), so neither inherited limit decides slot 34. No raw storage is edited. These test inputs are not a launch preset.

| Notification destination | Preopens | Expected guest result |
| --- | ---: | --- |
| 2000 | 33 | Export succeeds. All 33 acceptance pages at the sender and one open-request page per peer match block zero, the exact encoded messages and queue ranges. |
| 2000 | 34 | Genesis construction traps in `GenesisBuilder_build_state`; no raw file is produced. The backtrace does not identify a typed dispatch error or expose an intermediate state. |
| 2001 (control) | 34 | The same guest exports all 68 expected pages. Only the sending para differs from the refused input. |

This binds the destination-specific **depth** boundary for one mandatory writer to the saved guest. It does not test the independent body ceiling, dispatch rollback in a running block, queue pruning or delivery to any parachain.

## Offline 2611 body executor graph

Run `check-wasm-body.sh --check-2611-host CANDIDATE_WASM NEW_STAGE_DIRECTORY` with the pinned ordinary 2611 guest, Rust 1.94.1 and a populated offline Cargo home. This mode checks the input digest, stages the replay sources and [host manifest](wasm-call-2611.toml), resolves a private copy of `template/Cargo.lock`, checks its derived digest, then requires locked offline metadata. The retained stage links to the checkout's shared `crypto-bigint` package; it is not a portable snapshot. No guest is copied or executed, no CLI is needed, and no build or API compatibility is established.

| Executor | Packages / dependency edges | sc-executor / Wasmtime | Derived host lock SHA-256 |
| --- | --- | --- | --- |
| Historical 2609 | 504 / 1,633 | 0.51.0 / 36.0.21 | `6f2b29ad40a4ee33f76a8d19c0364ccc41f6394f1647fd6f0ac15f59cd05e065` |
| Previous diagnostic 2611 | 541 / 1,720 | 0.52.0 / 36.0.24 | `7a3bbe28a65a9917f25e698ec11cb42124d4651102100cf5bb0e9477dcf5deae` |
| Diagnostic 2611 | 541 / 1,720 | 0.52.0 / 36.0.25 | `e097a158bcc793aca6b78fcc3f6dac77f88bf8bf939893796448cd2dbad57b0c` |

Relative to the previous diagnostic, only the Wasmtime family (29 packages) and `curve25519-dalek` (4.1.3 → 4.1.4) change version and checksum. The host-only check passed; the compilation and guest executions below belong to the previous diagnostic, not this new executor.

The 2611 host follows the template rather than the guest producer for codec (3.8.0) and JSON (1.0.157). All 539 registry name/version/checksum tuples occur in the template seed; 282 also occur in the historical host lock. The only other packages are the host and local `crypto-bigint` 0.5.5. A standalone manifest does not inherit workspace patches: without the explicit patch, Cargo chose registry 0.5.5 and omitted `ctutils` and `cmov`. The lock does not authenticate local source bytes.

In the staged directory, separate Rust 1.94.1 `cargo check --offline --locked --all-targets` and `cargo clippy --offline --locked --all-targets -- -D warnings` passed without changing the manifest or lock. Neither emitted host diagnostics; the shared `crypto-bigint` dependency reported `sidefuzz` and an unused `macros::*` import. The existing `CodeExecutor::call` use still type-checks; the new timeout method requires no caller change. All 23 literal runtime API names in the nine staged Rust files were present as function exports in the pinned ordinary guest. These static checks do not test SCALE compatibility or execute the guest.

## SDK-specific synthetic body checks

Run `check-wasm-body.sh --diagnostic-2611 [--discovery|--slot|--recovery|--replacement|--compound|--direct|--deposit|--signed-size] RELAY_CLI CANDIDATE_WASM` with the same pinned inputs as the genesis diagnostic. It verifies private copies, stages the checked host and exports three body states, four discovery states or the selected mode’s `scheduled-33` fixture. `--deposit` also exports `paid` and verifies the pair before running either state. It runs each arm with locked offline Cargo and finishes with Clippy. Each arm prints its own pass line only after a zero exit; a failure stops the script. Both SDK selectors offer the same body modes, not interchangeable CLI, guest or host inputs.

The script stages the Rust ABI companion of the selected manifest as `sdk.rs`. [2611](wasm-call-2611.rs) requires HRMP error 24 for `NotificationNotQueued`; [2609-2](wasm-call.rs) requires 20. The 2611 immediate deposit path (`hrmp/deposits.rs::resume`) completes the request and acceptance before emitting the force-open event. At depth 32 the Root `Utility::force_batch` therefore requires 38 events, including `Requested`, `Accepted`, `ForceOpened` in order with the exact channel terms, versus 35 in the legacy batch. A forced replacement retains its wrapper event on both lines. The checker compares the complete event vectors, not a subsequence or either SDK's result.

With the aligned ordinary guest and the 2611 CLI, `empty`, `depth-32` and `depth-33` each exited zero. The controls covered seven 36-count sweeps, body sizes 105,467/105,468 B, destination-specific quotes, compound open and forced replacement with both forwarded histories, and close with one slot versus none. The earlier legacy expectations failed against this guest at the compound event count and the full-queue close error. This is dry-run and runtime API evidence, not committed block replay, inclusion or delivery.

The 2611 `--discovery` run passed all four cases with unchanged [first-block discovery](#exact-guest-first-block-version-discovery) and [core assignment](#exact-guest-core-assignment-without-inclusion) checks. `discovery-32` subscribed para 2000 with ID 0. `discovery-33` and `scheduled-33` subscribed para 2001 with ID 1 and independently replayed each unsealed inherent-only block from its own genesis. Both matched their respective author roots and preserved all 33 pages and the MQC for para 2000. Neither had a claim or pending candidate. `discovery-empty` checked direct open and acceptance at depths 32/33 and bidirectional establishment at 31/32, including both message histories and discovery demand. These cases do not establish BABE slot replay, backing or inclusion.

The 2611 `--slot` check passed on both the retained `scheduled-33` discovery genesis and a fresh CLI export. All seven unsealed [BABE blocks](#exact-guest-first-babe-slot) matched their independent replay roots within each run. At slot 601 session 1 scheduled core 0 for para 2000 with five claims. Substituting the on-demand `discovery-33` genesis in the host failed at that exact check: core 0 was free and the claim queue empty. Backing and the first availability vote in the scheduled run left all 33 messages intact. [Inclusion](#exact-guest-availability-and-dmp-prefix-removal) at slot 604 removed only the oldest two; slot 605 retained the same 31-message suffix and unchanged MQC without a second inclusion. Independently generated proofs and block roots are not cross-run pins. The synthetic candidate does not establish PVF execution, node import or delivery to a parachain.

The 2611 `--recovery` check passed through block 39 on both the retained scheduled genesis and a fresh CLI export. In the [idle control](#exact-guest-idle-discovery-after-inclusion), freeing two slots did not restore discovery demand for para 2000. All 28 remaining peers were served by block 34. Even with no competing requests at blocks 35–36, the 31-message suffix and MQC stayed unchanged. [Fresh traffic](#exact-guest-fresh-traffic-after-inclusion) at block 37 created demand; block 38 appended the subscription for query 35. Block 39 preserved both appended messages and the updated MQC without a duplicate. This shows a new request rather than an automatic retry. It does not show delivery or a response.

The 2611 [replacement](#exact-guest-replacement-retry-after-inclusion) and [compound](#exact-guest-compound-establishment-after-refusal) modes each passed nine linked blocks on the shared `prepare-replacement` export and again through the CLI. This `scheduled-33` input differs from discovery by declaring V5 for 2000 and 1033. At full capacity, HRMP error 24 preserved the original request in `--replacement` and left no request or peer notice in `--compound`. Both retries succeeded after inclusion, installed the channel and rejected a duplicate with error 6. The checks cover inner sudo results, request state and both notification histories, not HRMP payload delivery.

Both 2611 [direct notification retries](#exact-guest-direct-notification-retry-after-inclusion) passed nine blocks on `prepare-direct` genesis and again through `--direct`. Only para 2000 lacked a known version. Refusal left no new demand for it and preserved competing requests. Each successful retry added one notice and one discovery entry at block 7; block 8 consumed that entry for subscription 8. Block 9 preserved the full queue and MQC whether cancellation succeeded (open) or failed (accept). Both [bare call declarations](#declared-weight-of-direct-hrmp-calls) matched before refusal and success.

All four 2611 [non-system deposit cases](#exact-guest-non-system-notification-deposits) passed nine blocks each on paired `prepare-deposit` states and again through `--deposit` with fresh exports. Only `Configuration::ActiveConfig` differed across 551 top-level entries. Substituting the zero-deposit export for the paid one failed the pair check. On both author and replay the host compared the full sovereign account rows after each block, including after refusal, retry, duplicate and cancellation. The zero controls bypass deposit changes; the paid cases exercise Rococo’s immediate `Hrmp` provider, not a deferred provider.

The 2611 `--signed-size` run passed 12 linked blocks on the retained `prepare-replacement` genesis and again on a fresh CLI export. The [signed sends](#exact-guest-signed-origin-body-size-in-committed-blocks) added 69 B of origin to 105,398/105,399 B authored messages. Para 2000 accepted the routed 105,467 B with space and rejected 105,468 B even with space; para 1033 accepted the larger body. At depths 32 and 33 the [fee queries](#exact-guest-a-fee-quote-is-not-a-dmp-ticket) each read the bounds once without changing state. The respective sends matched the four-read success and one-read refusal traces. Both destinations’ exact queues and MQCs matched on author and replay. These checks do not qualify the historical caller inventory for 2611.

The legacy selector retains its own guest and host-lock checks. The current template seed did **not** reproduce that lock. An isolated metadata-only control reproduced its digest with the `v0.7.29` template seed and registry `sp-api-proc-macro` 29.0.0 instead of the cache-selected 29.0.1. This is historical identification, not a fallback or approval to substitute either graph. The results below describe the historical profile; only the cases explicitly identified above also have 2611 evidence.

## Exact guest: DMP body size with an empty queue

Run `check-wasm-body.sh --legacy-2609-2 CANDIDATE_WASM` with the pinned CLI, Rust 1.94.1 and the offline host dependencies. Set `CARGO_TARGET_DIR` to reuse compiled dependencies. The script stages a separate executor from `wasm-call.toml`, checks its resolved lock and uses the pinned guest to generate each raw genesis and call its runtime APIs. The synthetic paras have one-byte heads and code, known XCM version 5 and no fallback version. Neither the host nor the script builds a relay or parachain guest.

In the empty-DMP state the same tagged, versioned body goes through three paths. The explicit trailing topic keeps the router from appending bytes; the host ceiling is 512 KiB. Each column below is checked against the same entry state.

| Guest call | 2000: 105,467 B; 2001: 105,468 B | 2000: 105,468 B |
| --- | --- | --- |
| `XcmPaymentApi_query_delivery_fees` | One positive quote in the relay asset; storage root unchanged | `Unroutable`; storage root unchanged |
| Dry-run: Root downward-XCM wrapper | Exact forwarded XCM at the requested destination | `ExceedsMaxMessageSize`; nothing forwarded |
| Dry-run: Root `XcmPallet::send` through the child router | Exact forwarded XCM at the requested destination | `SendFailure`; nothing forwarded |

The quote validates the route; it does not reserve a queue slot or hand a ticket to the caller. Each simulated send starts a new dispatch. The dry-run API clears the queues before dispatch and rolls back afterward, including on success. Its output is evidence of simulated enqueue, not a persistent DMP page, a stale-ticket test or a parachain receipt.

## Exact guest: signed-origin body size in committed blocks

`check-wasm-body.sh --legacy-2609-2 --signed-size CANDIDATE_WASM` uses the full scheduled genesis with known V5 endpoints, then waits for inclusion to remove two of para 2000's 33 messages. The test signs ordinary `XcmPallet::send` calls using the public development Bob key. Each mortal transaction is bound to the synthetic genesis and its relay parent. The explicit `SetTopic` is retained; the router prepends `DescendOrigin` with Bob's account. The body limit applies to the resulting versioned XCM, not the authored message, signing payload or extrinsic length.

| Block | Destination and routed size | Expected state after authoring and replay |
| --- | --- | --- |
| 7 | 2000, 105,468 B | Valid extrinsic, dispatch `SendFailure`; both free slots remain and the 31-message suffix and MQC are unchanged. |
| 8 | 2000, 105,467 B | The exact routed bytes occupy slot 32, following the original suffix. |
| 9 | 2000, 105,468 B | `SendFailure` even with the last slot free. No change to either destination's DMP. |
| 10 | 1033, the same 105,468 B | One exact page and one MQC link at the peer; no change at 2000. |

The comparison is over persisted relay queues and their MQCs. A dispatch error does not roll back the entire signed extrinsic or imply the block root is unchanged. No parachain executes the payload in this test.

## Exact guest: a fee quote is not a DMP ticket

The last two `--signed-size` blocks use the **same routed 105,467-byte body** for para 2000. With one slot left, a fee query returns a positive quote without changing the state root. An ordinary signed send then takes slot 33. At full depth the next fee query returns `Unroutable`; a fresh signed send returns dispatch `SendFailure`. Both chains of messages and their MQCs are checked after independent block replay. The calls use separate transactions, not a ticket kept from the quote.

A read-only host trace selects the V1 queue-bounds key inside the individual guest calls. Each quote reads it once. During the successful signed dispatch the reads are `[2,34)` three times, then `[2,35)` once. The pinned source maps these to route validation, final enqueue validation, page insertion and the post-insertion length check. The full-queue refusal reads `[2,35)` once. These are storage accesses, not four distinct proof charges, and the trace does not inject a queue update.

| Pinned source boundary | Ticket lifetime |
| --- | --- |
| `ChildParachainRouter` in `polkadot-runtime-common 34.0.0`, wrapped by Rococo's `WithUniqueTopic` | Internal value holds configuration, destination and encoded body; the wrapper also carries a topic. It contains no slot reservation. Delivery calls `queue_downward_message`, which reads current occupancy. |
| XCM payment API and executor delivery-fee estimation | Validation discards the ticket; only fees are used. No public call accepts a ticket from a prior quote. |
| Ordinary XCM send, remote transfer and treasury payment | Validation and delivery are synchronous. The intervening fee path uses the configured local Balances adapter and treasury fee handler, not a child-message append. Local transfer execution in `execute_xcm_transfer` precedes remote-send validation; a treasury query ID is not a delivery ticket. |
| Executor sends, subscriptions and coretime notifications | Executor sends may take a fee before delivery; the V5 `send_xcm` helper validates and delivers consecutively. Rococo's asset locker, exchanger and message exporter are `()`; generic bridge and lock adapters do not establish another ticket lifetime here. |

No reviewed caller of the pinned ordinary guest exposes, stores or hands off a live ticket across another DMP append. The **changed-depth** delivery refusal is therefore covered by the native `router_ticket_rechecks_depth_at_delivery` test; the guest run covers ordinary final validation at unchanged pre-append depth. This classification depends on the router, callers and fee/asset adapters. Revisit it if any of them changes; do not add a consensus export to expose an otherwise internal ticket.

## Exact guest: compound HRMP refusal

The default `check-wasm-body.sh` run also initializes an empty state at block 1 so that FRAME emits events. Inside each dry-run, a Root `Utility::force_batch` first queues 32 or 33 distinct topic messages for para 2000, then tries twice to establish the same HRMP channel from 2000 to 1000. Filling the queue inside the simulation avoids losing the pressure to dry-run's initial queue clearing. Successful batch items stay visible to later items; the outer dispatch result alone does not distinguish success from refusal.

With one slot free, the first establishment must send the open notice to 1000 and append the acceptance in slot 33 at 2000. The repeated open must report `OpenHrmpChannelAlreadyRequested` without appending anything. With no room, both establishments must report `NotificationNotQueued`; all 33 earlier messages must survive unchanged and no open notice may remain at the peer. The second error also checks that no earlier open request blocks the retry. This observes the simulated call's effects, not a committed block, a release of capacity, or every storage key touched by HRMP.

## Exact guest: forced HRMP replacement

In the same empty-state mode, a separate dry-run opens a request for channel 2000 → 1000 with capacity 2 and a 64-byte message limit. After filling the controlled queue, the manager attempts to replace the request with capacity 8 and a 1,024-byte limit. A final cancellation by the original sender probes the request left by the manager. All calls are simulated; no key signs and no channel is created on a network.

| Depth before replacement | Manager call | Request read by sender cancellation |
| --- | --- | --- |
| 32 | Succeeds; the peer sees the replacement notice and the acceptance takes slot 33 | Confirmed, capacity 8, limit 1,024 B. Cancellation fails with `OpenHrmpChannelAlreadyConfirmed`. |
| 33 | `NotificationNotQueued`; the peer retains only the original notice | Unconfirmed, capacity 2, limit 64 B. Cancellation succeeds. |

The harness checks every item event and both ordered message lists. The SDK host's `state` trace supplies the complete SCALE value returned by `Get` for this channel's request key; the checker requires a read of the replacement terms and the final read matching the expected row. Without this observation a successful cancellation would establish an unconfirmed request, not its stored terms. The observer changes no guest code or storage. Neither arm executes a retry after a real slot release.

## Exact guest: direct open and acceptance with unknown versions

In the empty `--discovery` state, para 1000 can either request a channel to para 2000 or accept a pending request from it. Both calls send their own notification to 2000. For acceptance, the setup request has already sent one notice to 1000 and created one discovery entry there; those effects must survive a later refusal. Each independent dry-run fills the controlled DMP queue, attempts the same para-origin call twice and then probes the request by sender cancellation.

| Slots free at 2000 | Direct open | Direct acceptance |
| --- | --- | --- |
| One | One open notice; duplicate rejected; sender can cancel the request. | One acceptance; duplicate rejected; sender cannot cancel the confirmed request. |
| None | Both attempts refused; sender finds no request. | Both attempts refused; sender can still cancel the original unconfirmed request. |

An unrelated open reads the discovery queue after cancellation. Para 2000 must appear exactly once with count one when the notice fits, and not at all otherwise. The check compares the entire queue (including any setup demand), all forwarded histories and item events. It tests calls exposed by the relay guest, not the native Rust helpers outside a dispatch transaction. It neither prunes nor retries after real slot release.

## Exact guest: bidirectional system channel

The `--discovery` route includes an empty genesis with unknown destination versions and fallback V5. A simulated para 2000 calls `establish_channel_with_system(1000)` twice inside a batch that preserves independent item outcomes. Distinct messages first fill its DMP queue to depth 31 or 32. The guest must satisfy both directions within one establishment; it cannot leave the first direction open if the reverse open notice does not fit.

| Free slots at 2000 | Item results | Observable state inside the dry-run |
| --- | --- | --- |
| Two | Establishment succeeds; duplicate reports an existing request | Each destination gets its exact open and acceptance in order. Processing two requests creates both channels. Discovery demand for each destination is two. |
| One | Both attempts return `NotificationNotQueued` | Neither destination retains a partial notice; all prefix messages survive. Zero open-request witnesses suffice for processing and neither channel exists. Neither destination retains discovery demand. |

A zero-deposit channel check probes both directions after processing. An unrelated open then reads the existing discovery queue before adding its own entry; the host checks that read and the probe's separate forwarded notice. The simulation neither signs nor imports a block and does not free a slot between attempts.

## Exact guest: channel close under DMP pressure

The default `check-wasm-body.sh` run starts with channel 2000 → 1000 opened at genesis. Inside each dry-run, after DMP clearing, it fills para 2000's queue with distinct messages. Para 1000 requests closure twice; the manager then processes requests with count witnesses zero and one. A deposit check and a final close probe whether the channel still exists.

| Slots free at 2000 | Requests and processing | Result inside the simulation |
| --- | --- | --- |
| One | First request emits one closing notice; duplicate reports closure underway. Zero witness fails; one succeeds. | The channel row is absent; the final close finds no channel. |
| None | Both requests return `NotificationNotQueued`; even a zero witness suffices for processing. | The deposit check succeeds, the final close again reaches notification refusal, and the complete channel row matches its original bytes. |

The checker compares all forwarded messages, including the entire initial batch prefix, and every item event. It does not send an HRMP payload, import a block, or perform a retry after inclusion releases space.

## Exact guest: router admission with occupied queues

The same script exports two more genesis states. Both contain 33 acceptance notifications for para 2001; para 2000 has 32 in one state and 33 in the other. The guest builds these queues by preopening HRMP channels, not by inserting raw pages. The harness reads each queue with `ParachainHost_dmq_contents` and checks every block number and encoded notification in order.

With those queues intact, the harness queries delivery fees for a topic-only XCM and a maximum-size body. Para 2000 must return a quote for both with one free slot and `Unroutable` for both at depth 33. Para 2001 must continue to quote both at depth 33. Each query must preserve the state root and each queue must still return its original messages. Neither occupied state is passed to the dry-run API. No ticket is kept or delivered in this test.

## Exact guest: candidate processed count

`check-wasm-body.sh` also calls `ParachainHost_check_validation_outputs` against the same three unmodified genesis exports. Its host uses the SDK's `CandidateCommitments` to encode the input. All queued messages were sent at relay block zero and are eligible; the HRMP watermark is zero and all other commitment fields stay fixed.

For para 2000 the harness checks queues of length 0, 32 and 33. In the two occupied states, para 1032 has respectively one or two open requests and para 1033 has none. For each of these seven destination/state pairs it tries counts 0–34 and `u32::MAX`. Only zero is admissible for an empty queue, and only 1 through that destination's queue length for a nonempty one. Each answer must preserve the state root; the complete ordered queue must match before and after the sweep. A positive answer does not back a candidate, prove parachain processing, or prune a page.

## Exact guest: first-block version discovery

Run `check-wasm-body.sh --legacy-2609-2 --discovery CANDIDATE_WASM` for the empty-state HRMP checks above and three preopen states. Two preopen states use the on-demand para kind; the third changes only full-queue para 2000 to the genesis kind with assigned coretime. HRMP preopens create discovery entries for senders **and** receivers. Para 2000 has 32 or 33 acceptances, para 2001 has three, and each receiver has one or two open requests. All destinations have unknown versions; fallback encoding is V5. The harness verifies the queue of discovery requests before invoking the guest's `Core_initialize_block` with a synthetic first header.

| Initial depth at para 2000 | Expected result after initialization |
| --- | --- |
| 32 | Para 2000 receives `SubscribeVersion` ID 0 in slot 33. Para 2001 retains its discovery request; its DMP queue is unchanged. |
| 33 | Para 2000 consumes ID 0 without a subscription, query row or DMP append. Para 2001 receives ID 1 in the same initialization. Neither sender remains queued for discovery. |

The check compares the ordered DMP prefixes, recomputes both MQCs, decodes the new notification and checks its height, query row, local notifier, next query ID and the remaining demand. These assertions cover initialization, not a received response or a later retry.

## Exact guest: core assignment without inclusion

The two full-queue `--discovery` arms continue through an inherent-only first relay block. The parent header uses the V1 state root of the corresponding raw genesis, not the raw file hash. The guest builds the timestamp and empty parachains inherent; the harness discards construction writes before applying the returned extrinsics. It requires successful dispatch, checks the finalized header against the author's state root and re-executes the same block through `Core_execute_block` on a separate copy of genesis.

The harness reads the exact genesis schedule for core 0 beginning at block 1: the assigned arm must contain a full allocation to task 2000 with no end or successor; the on-demand control must not have that row. After replay, both states have two active validators but no validator group, visible availability core or claim. The first-block backing prerequisite is therefore **not met**, even in the arm with a recorded schedule. Neither arm may have a pending candidate or change the 33 DMP pages or their MQC after initialization. The stored allocation alone neither makes a core available in that session nor acknowledges DMP. The block has no BABE pre-digest or seal, uses a slot-zero test timestamp, and is not node-import or consensus-finality evidence. The one-byte para head and validation code are fixtures, not a PVF execution or a DEOS registration.

## Exact guest: first BABE slot

The first block is the baseline for the session-boundary comparison below.

Run `check-wasm-body.sh --legacy-2609-2 --slot CANDIDATE_WASM` on the same assigned, full-queue genesis. The guest BABE APIs supply the slot duration, epoch length, mode, randomness and authority list. The checker requires `PrimaryAndSecondaryVRFSlots` and both expected public development authorities in order. It selects the secondary author using the SDK's big-endian hash residue and generates a VRF proof for slot 1 and epoch 0. Host verification must pass for that author and fail for the other authority, the next slot and the next epoch.

The guest initializes the header with that pre-digest, applies timestamp and empty parachains inherents and finalizes. Independent execution of the same block from genesis must reproduce the root. Both states must show the expected timestamp, current slot and epoch start, and retain para 2000's complete 33-message history and MQC. The check compares roots within a run; it does not pin VRF proof bytes. The first block by itself does not establish a session change.

## Exact guest: first session boundary

The first three linked blocks in the `--slot` run use slots 1, 600 and 601, not 601 consecutive blocks. Slot 600 is the last slot of epoch 0. For slot 601 the host reads the next epoch from the parent guest and uses its authorities, randomness and index for the secondary VRF. Each block contains a timestamp and empty parachains inherent. Replay starts from an independent genesis and executes the identical block sequence without seeding scheduler or session storage.

At each height the checker compares the active epoch to the epoch used for the proof, reads the Session pallet's index, and separately checks the para-host session index for the child, validator group, availability cores, claim queue and pending candidates. At slot 600 the session remains zero with no groups, cores or claims. At slot 601 the session and epoch become one. Group 0 contains validator indices 0 and 1; core 0 is scheduled for para 2000, with five consecutive claims for it. No pending candidate appears and the 33 DMP pages and MQC stay unchanged. A scheduled core is an opportunity to submit a candidate, not backing, availability, PVF execution or an acknowledgement. These unsealed blocks exercise runtime execution, not node import or consensus finality.

## Exact guest: backing without DMP acknowledgement

At slot 602 a fourth block carries one synthetic V2 candidate for para 2000. The host checks the free-core PVD against block 3's number, state root and original para head, and the code hash against the one-byte fixture. It binds the descriptor and both development validator statements to the actual relay parent, core and session. The statements are signed in group order and the host rejects either signature when checked against the previous session context. No malformed signature is submitted to the guest in this check.

The candidate declares two processed downward messages and a new head. The guest-generated inherent must retain the complete submitted candidate. After block execution and independent replay, the pending receipt must match the full descriptor and commitments, core 0 must be occupied by its hash with no availability votes, and the original para head, all 33 messages and their MQC must remain intact. The proof-of-validity and erasure hashes are placeholders. This establishes relay backing on the fixture, not PVF execution, availability or parachain custody.

## Exact guest: availability and DMP prefix removal

The same `--slot` run submits one signed availability bitfield in each of two successive blocks. Each vote identifies core 0 and is signed against its own relay parent in session 1. The guest-generated inherent must preserve the bitfield. Both the author and the independent replay check the full pending receipt, the installed head, core state, candidate events and the complete ordered DMP suffix against genesis.

| Block (slot) | Availability input | Expected relay state after execution |
| --- | --- | --- |
| 5 (603) | Validator 0 | Same occupied core and pending receipt, only bit 0 set. Original head and all 33 messages remain. |
| 6 (604) | Validator 1 | Exactly one inclusion event for the receipt. The new head is installed, the receipt is no longer pending, and precisely the oldest two messages are removed. |
| 7 (605) | No votes or candidates | No further candidate event. The new head and the same 31 messages remain. |

Pruning must not change the stored DMP MQC. Signed votes exercise relay-side enactment; the fixture neither recovers availability data nor proves receipt of the bodies on a parachain.

## Exact guest: idle discovery after inclusion

`check-wasm-body.sh --legacy-2609-2 --recovery CANDIDATE_WASM` extends the slot replay beyond the block that released two DMP slots. Through block 36 no new traffic is sent to 2000. Other destinations still have discovery requests, so absence of a subscription in the first block after release alone cannot distinguish absent demand from delayed service.

From inclusion onward the check follows the complete discovery queue on both author and replay. For each remaining peer it checks the removed request, assigned query ID, notifier, ordered DMP messages and recomputed MQC. Two further blocks after the last peer test the case where no other destination competes for service. Throughout this comparison para 2000 must retain the 31-message suffix and its original MQC without acquiring a local version notifier. This is the no-traffic control for the next three blocks.

## Exact guest: fresh traffic after inclusion

Block 37 carries one ordinary `XcmPallet::send` to para 2000 from the public Bob development identity. The offline test constructs a mortal transaction bound to this synthetic genesis and block 36; it does not use Root, write a discovery row or contact a node. The same extrinsic bytes follow the inherents in independent replay.

| Block | Expected DMP and discovery state for para 2000 |
| --- | --- |
| 37 | The original 31 messages followed by the sender's tagged XCM with its descended account origin. One demand entry; next ID 35, with no notifier or query registered. |
| 38 | One `SubscribeVersion` for query 35 takes the last slot. The demand entry is consumed. The local notifier maps to 35, the query is inactive pending a response, and the next ID is 36. |
| 39 | No new message, demand or query. The full queue and MQC still equal block 38's. |

The checker verifies both appended MQC links starting from the preserved head after pruning. Sending a subscription and recording the local query do not establish that the parachain received it or answered.

## Exact guest: replacement retry after inclusion

`check-wasm-body.sh --legacy-2609-2 --replacement CANDIDATE_WASM` uses the full scheduled genesis with V5 known for the two endpoints, 2000 and 1033. This isolates mandatory HRMP notices from discovery traffic. Channel 2000 → 1033 is initially absent. Mortal development-manager calls are confined to the synthetic chain; the test does not write HRMP or DMP rows. It checks both endpoint histories and MQCs, the complete open-request and channel rows after each block, and the inner sudo result from individual System event appends in authoring and replay.

| Block | Expected result |
| --- | --- |
| 4 | Para-origin setup opens an unconfirmed request for capacity 2, message limit 64 B. Only the peer receives the open notice. |
| 5 | The manager attempts replacement at depth 33. `NotificationNotQueued` leaves the original request intact and neither destination gains a notice. |
| 6 | Availability-based inclusion removes the oldest two DMP messages; it does not change the request. |
| 7 | The same manager call succeeds. The peer gets one replacement notice and para 2000 gets one acceptance. The confirmed request now specifies 8 messages and 1,024 B. |
| 8–9 | Manager processing consumes the request and installs a channel with the replacement terms. A duplicate attempt on that channel returns `OpenHrmpChannelAlreadyExists` without changing either history. |

This tests one relay-side management and processing path on the synthetic pair. It does not import a sealed block, send an HRMP payload or register the DEOS parachain.

## Exact guest: compound establishment after refusal

`check-wasm-body.sh --legacy-2609-2 --compound CANDIDATE_WASM` uses the same genesis and endpoints as `--replacement`, but starts with no pending request. In blocks 4 and 5 the manager calls `sudo_establish_hrmp_channel(2000, 1033, 8, 1024)`. Both inner calls must return `NotificationNotQueued`: the open notice to 1033 cannot survive refusal of the acceptance at full para 2000. Both histories and MQCs, the request row and list, the sender and recipient counts, and the channel row are checked after each block.

After inclusion frees two slots in block 6, the identical inner call must succeed in block 7: one open notice to 1033, one acceptance to 2000 and one confirmed request. Processing in block 8 must install the channel and clear the request and its counts. The block 9 duplicate must return `OpenHrmpChannelAlreadyExists` without another notice. The signed fixture runs offline, with independent block replay; it neither imports a sealed block nor checks HRMP payload delivery.

## Exact guest: direct notification retry after inclusion

`check-wasm-body.sh --legacy-2609-2 --direct CANDIDATE_WASM` runs two independent nine-block sequences from the same raw genesis. Only para 2000 has an unknown XCM version; V5 is the fallback. The public development manager supplies the parachain origin for the individual HRMP dispatchables. Within each sequence, the failed request, inclusion and retry are linked blocks on one state, not independent dry-runs.

| Call by para 1033 | Full queue at 2000 | Retry in block 7 after two slots are released |
| --- | --- | --- |
| Open 1033 → 2000 | No open request, notice or new discovery demand survives. | One unconfirmed request and one open notice. The sender can cancel it in block 9. |
| Accept 2000 → 1033 | The original request stays unconfirmed. Its open notice to known-version 1033 survives; no acceptance or new demand for 2000 appears. | The original request becomes confirmed and one acceptance reaches 2000. Sender cancellation is refused. |

In each sequence the block 7 notification creates one discovery entry but no subscription yet. The preopens leave discovery demand for other destinations even though their versions are known after genesis. The checker retains their ordered entries and query rows. Block 8 initialization consumes the new entry for 2000 and appends `SubscribeVersion` for ID 8; the duplicate HRMP call must not create another notice or discovery entry. Block 9 retains the exact 33 messages and MQC from block 8. This checks local registration and the inactive query row, not a received version response or delivery to an executing parachain.

## Exact guest: non-system notification deposits

`check-wasm-body.sh --legacy-2609-2 --deposit CANDIDATE_WASM` runs the same nine-block open/accept sequences with para 2002 instead of system para 1033. Both test parachains are non-system and both sovereign accounts are endowed at genesis. The two raw genesis exports differ only in `Configuration::ActiveConfig`: the paid arm sets sender/recipient deposits to 700,000,000,000 and 900,000,000,000 base units, respectively; the comparison arm leaves both zero. The test verifies both complete SCALE account rows after each authored and replayed block, in addition to the request, notices and discovery state.

| Paid case | Before release | Successful retry and later behavior |
| --- | --- | --- |
| Open 2002 → 2000 | Full-queue refusals leave both accounts at their genesis state. | The sender's free balance decreases by its deposit and the reserve increases by the same amount. A duplicate does not reserve again. Block 9 cancellation releases the full reserve and restores the original account row. |
| Accept 2000 → 2002 | Setup reserves the sender deposit at 2000. Full-queue acceptance refusal keeps it and leaves 2002 unchanged. | The recipient at 2002 reserves its own deposit. Duplicate acceptance and refused cancellation leave both reserves intact. |

Both zero-deposit paths leave the two account rows unchanged. All deposits are diagnostic inputs, not launch parameters. The Rococo-local preset sets both to zero; the pinned runtime also has Root setters that schedule configuration updates, rather than immediately mutating active values. This run exercises genesis configuration only, not a scheduled update or an unfunded sovereign. There is no channel installation or Weight measurement in this test.

## Declared Weight of direct HRMP calls

In each `--direct` sequence the host queries `TransactionPaymentApi_query_info` before the block 5 refusal and block 7 success. The query takes a bare extrinsic containing the inner HRMP call, not the signed manager wrapper. It must leave the initialized state root unchanged and return the same Normal-class declaration in both states. The bare extrinsic is never applied; its zero partial fee says nothing about authorization or cost.

| Inner call | Base RefTime (ps) | DB reads/writes | 2609-2 and 2611 declarations (ps / proof bytes) |
| --- | ---: | ---: | ---: |
| `hrmp_init_open_channel` | 54,902,000 | 10 / 5 | 804,902,000 / 3,975 |
| `hrmp_accept_open_channel` | 54,023,000 | 7 / 4 | 629,023,000 / 4,187 |

Rococo binds `weights::polkadot_runtime_parachains_hrmp::WeightInfo<Runtime>` and charges 25,000,000 ps per DB read and 100,000,000 per write. In 2611 both dispatchables also add `DepositProvider::weight_of_try_set_deposit()`. Rococo binds `DepositProvider = Hrmp`, whose immediate implementation in `hrmp/deposits.rs` returns zero additional Weight. This does not imply zero deposit work. The counts in the table are inputs to those formulas, not observed accesses in the replay. The declared proof bytes are estimates from the generated file, not witnesses measured by this query.

The pinned pallet benchmarks use paras 1 and 2, check success events, and do not fill the notification destination or check refusal. The generated storage comments list `DownwardMessageQueues` and the MQC head, not the current V1 page and its bounds. Neither benchmark establishes a bound for an unknown-version notification to 2000, including the tentative discovery and request updates rolled back on refusal. An unchanged declaration across those outcomes does not show that the coefficient is too low or sufficient. Qualification needs both RefTime and ProofSize for the patched success and rollback paths before selecting a production declaration.

## Benchmark-only direct HRMP fixtures

`check-native.sh --hrmp-benchmarks CARGO_REGISTRY_ARCHIVES` stages a separate overlay in the HRMP pallet's FRAME v2 benchmark module. It supplies the four `#[benchmark(extra)]` endpoints below and a separate whitelist comparison. The ordinary relay build never applies this overlay. The native harness runs the generated benchmark setup and verification with a no-op recorder on Rococo Runtime. It does not derive weights from unit-test timing.

| FRAME case | State immediately before the recorded region | Expected dispatch |
| --- | --- | --- |
| `controlled_open_last_slot` | No request; 32 messages for 2000 | Open 1033 → 2000 and append the open notice in slot 33. |
| `controlled_open_full` | No request; 33 messages for 2000 | Refuse the notice; no request or discovery entry survives. |
| `controlled_accept_last_slot` | Unconfirmed request 2000 → 1033; 32 messages for 2000 | Confirm the request and append the acceptance in slot 33. |
| `controlled_accept_full` | Same unconfirmed request; 33 messages for 2000 | Refuse the notice; preserve the original request and peer notice. |

Setup enqueues distinct messages through DMP and creates the acceptance prerequisite through HRMP. The original endpoints require an unknown version for 2000, a known V5 peer, V5 fallback and an absent discovery queue. Only decoding the prepared pallet call and dispatching it with the parachain origin are inside the recording boundary. Afterward the fixture verifies the inner result, request terms, list and counts, lack of an installed channel, discovery, both page ranges, every ordered body and both MQCs.

The native run has no Wasm recording, and the fixture is not a worst case for every HRMP caller. Peer 1033 is a system parachain; these four cases do not exercise a paid channel deposit or a populated discovery queue. Before treating proof or DB results as the full cost, account for the runtime benchmark whitelist: `XcmPallet::VersionDiscoveryQueue` and `SafeXcmVersion` are whitelisted, and FRAME pre-reads whitelisted keys before starting the recorder. Keep verification runs separate from cost samples: the native assertions inspect full queues, while the benchmark runner collects DB counters after the instance returns.

## Running the HRMP fixtures in a benchmark guest

For SDK 2611, run `check-hrmp-benchmarks.sh --diagnostic-2611 BENCHER BENCHMARK_WASM` with the stock Linux x86_64 `frame-omni-bencher` 0.30.0 and the [aligned non-fast benchmark guest](#diagnostic-benchmark-enabled-2611-wasm-build). The script checks both private copies against fixed digests before execution. The four open/accept last-slot and full cases passed using the synthetic genesis below. For a matrix, insert one option between `--diagnostic-2611` and `BENCHER`. The legacy examples below explain the same fixture dimensions; do not pass a caller-supplied digest in 2611 mode.

The aligned guest and pinned bencher completed all seven modes offline. Counts include repeated controls across modes. The 16 and 64 shared discovery rows matched their respective larger matrices in all five proof and DB columns. All 156 full-queue rows reported zero writes and repeat writes; this does not imply zero work before rollback.

| Option | Rows | Recorded dispatch proof increment (B) | Paid minus zero within matched setup (B) |
| --- | ---: | ---: | ---: |
| `--whitelist` | 16 | 514–1,020 | — |
| `--discovery-occupancy` | 64 | 514–1,140 | — |
| `--discovery-limit` | 128 | 514–4,366 | — |
| `--deposit` | 8 | 717–1,160 | +140 |
| `--deposit-limit` | 32 | 1,334–4,847 | +377 |
| `--deposit-width` | 32 | 1,345–5,174 | +339 |
| `--deposit-timing-canary` | 32 | 1,345–5,174 | +339 |

The paid contrast added one read and three repeat reads in each pair, plus one write only on success. Its differing proof increments across fixtures are not a fixed deposit charge. The 5,174 B observation was a paid last-slot open with a full-width discovery miss, not a proof ceiling. The canary matched all 32 width rows on proof and DB counts, with zero timing-pass proof bytes and positive elapsed times. Neither the canary nor the matrices establish qualified RefTime or Weight.

For the legacy build, use a fresh build directory and the same offline Cargo archive inputs as for the ordinary guest. `check-wasm-build.sh --hrmp-benchmarks CARGO_REGISTRY_ARCHIVES NEW_BUILD_DIRECTORY` applies the additional benchmark overlay and requests `rococo-runtime/runtime-benchmarks` from the staging workspace member. The SDK builds both non-fast and fast variants. Use only `target/release/wbuild/rococo-runtime/rococo_runtime.compact.compressed.wasm` under that directory and its SHA-256 from the successful build. The execution checker verifies the caller-supplied digest against a private copy. That comparison alone does not distinguish the SDK variants or establish build provenance; the build checks the non-fast include and staged guest dep-info. Do not feed either benchmark binary to ordinary formation checks or use it for registration.

`check-hrmp-benchmarks.sh --legacy-2609-2 BENCHMARK_WASM EXPECTED_SHA256` asks the verified bencher to construct synthetic genesis from that guest's `local_testnet` preset. It patches the inputs before genesis construction: V5 fallback, known V5 at 1033 but not 2000, two validators per core, 65,536-byte HRMP message ceiling and 512 KiB host DMP body ceiling. At this last setting the stock DMP depth threshold is 64, so it cannot explain a refusal at 33. The native benchmark fixture uses the same 512 KiB ceiling. Its initial 1 MiB control did not isolate the depth predicate: both limits rejected at 33.

The checker selects exactly the four extra cases and leaves verification enabled. It requires a result row for each named case and one separate DB and timing result per row. These runs check reachability and postconditions; a list of exported names alone would not. The resulting observations are not reference-host calibration, and the checker neither generates nor installs weights.

## Attributing the two XCM whitelist entries

Use `check-hrmp-benchmarks.sh --legacy-2609-2 --whitelist BENCHMARK_WASM EXPECTED_SHA256` with a diagnostic guest containing `controlled_notification_whitelist`. The same guest runs the four original endpoints as controls and visits all 16 categories of the extra case. The setting is a benchmark parameter, not consensus storage. Its upper two bits select open/accept and available/full capacity; its lower two bits remove neither key, only `VersionDiscoveryQueue`, only `SafeXcmVersion`, or both. The checker requires exactly one row for every category in each sample set.

The fixture checks that each target occurs exactly once as a main-trie key in the supplied whitelist. It preserves all other entries and their order. FRAME commits setup, pre-reads the remaining list and resets the DB tracker before the recorded dispatch. All arms retain the same dispatch and postcondition checks. For each endpoint the unchanged-list arm must reproduce the original endpoint's proof and DB counters before comparing any removal.

The printed proof bytes are the recorder's increment during dispatch, not the size of an isolated key or the total block witness. Read/write counts come from the separate tracking pass. A discarded write may have incurred execution work even when no write reaches the backend. Compare each removal to the same endpoint's unchanged list, and compare the joint change directly; two single-key proof deltas need not add. No timing slope or production coefficient across these categories has a useful interpretation.

## Measuring one prior discovery entry

`check-hrmp-benchmarks.sh --legacy-2609-2 --discovery-occupancy BENCHMARK_WASM EXPECTED_SHA256` checks 64 categories on one guest and genesis. The first 16 reproduce the original layout. The remaining three sets of 16 share an additional unknown-version para (2001), one tag-zero message at 2001 and an identical first tagged page at 2000. All retain the same 32/33 controlled depths. The four whitelist masks apply independently at each HRMP endpoint. Use the matched empty set, not the original 16, as the baseline for occupancy deltas.

| Setup | Discovery before dispatch | After successful open or acceptance |
| --- | --- | --- |
| Matched empty | Key absent | One entry: (2000, 1) |
| Update | (2000, 1) | (2000, 2) |
| Append | (2001, 1) | (2001, 1), then (2000, 1) |

Setup sends the first topic to both destinations. For the selected unknown destination it uses the pallet's actual HRMP version wrapper and notification sender; the other topic enters DMP already encoded. The matched empty arm enqueues both encoded topics without requesting a version. No setup writes a discovery row directly. Verification compares exact SCALE bytes (including presence) against the expected entries after success or refusal, and checks all three queues and MQCs. The native control compares all enumerable main-trie key/value pairs except the discovery key across the three matched setups before dispatch. One prior entry is not the configured maximum; these samples do not price a production path.

## Measuring the non-system deposit contrast

`check-hrmp-benchmarks.sh --legacy-2609-2 --deposit BENCHMARK_WASM EXPECTED_SHA256` uses one benchmark guest for two inputs differing only in the two HRMP deposit settings. In both, para 2000 has an unknown XCM version, para 2002 has known V5, and both sovereign accounts are funded by benchmark setup. Each four-case group covers open and accept at one free slot and at full depth. Acceptance starts with a real request and the corresponding sender reserve, if nonzero.

The recording boundary includes the decoded pallet call and its transaction, not funding, request preparation or postcondition reads. The fixture keeps both sovereign account keys out of the whitelist and excludes discovery and fallback from the pre-read list in both arms. After refusal it requires exact original account rows; after success it verifies the free/reserved split on the actor's account and the unchanged counterpart. Queue, MQC and request checks remain in force.

The checker prints one compact proof increment and DB tuple per case, plus an uncalibrated timing observation. Use one internal repeat: FRAME initializes the whitelist once per benchmark API call and does not restore it after each iteration. Use separate invocations to repeat the comparison, so each starts with the original list and verifies both removals. Compare paid to zero only at the same endpoint. The acceptance contrast includes the sender reserve already present in the paid prestate; rollback's zero committed writes do not remove execution and witness work. This comparison does not account for populated discovery, other account conditions, or target-host calibration.

## Discovery at the 100-entry bound

`check-hrmp-benchmarks.sh --legacy-2609-2 --discovery-limit BENCHMARK_WASM EXPECTED_SHA256` preserves the first 64 categories and adds 64. Each new group uses the same 100 unknown-version auxiliary paras (3000 through 3099) and the same tag-zero pages, with the original 32/33 DMP depths at para 2000. It varies only whether those pages pass through the version wrapper or enter DMP as already encoded bytes. The native test checks that all enumerable main-trie entries other than discovery match within the group before dispatch.

| Setup | Discovery before dispatch | After successful open or acceptance |
| --- | --- | --- |
| Limit empty | Key absent | One entry for 2000. |
| Update at limit | 99 auxiliary entries, then 2000 | The final counter becomes two; no change in width. |
| Append at last slot | 99 auxiliary entries, no 2000 | One entry for 2000 becomes the 100th. |
| Miss at limit | 100 auxiliary entries, no 2000 | Identical discovery bytes. HRMP still queues its mandatory notice when DMP has room. |

DMP refusal must preserve the original discovery bytes in every arm; the setup and verifier do not edit the queue directly. Compare the four whitelist masks separately at each matching HRMP endpoint and use the limit-empty arm as the width control. The saturated miss concerns only the best-effort discovery request, not the mandatory HRMP notice. These cases cover the configured **entry count** with child locations and a system peer, not the largest encodable locations, every state trie or the combined paid-deposit corner.

## Maximum encoded discovery width

`check-wasm-formation.sh --legacy-2609-2 --discovery-width ORDINARY_WASM` runs the pinned ordinary guest's genesis builder on two synthetic states. Both contain the same 102 maximum-width child IDs and para 2000 with one-byte fixture heads/code. Fifty disjoint preopens produce exactly 100 ordered V5 discovery entries. A 51st preopen leaves the discovery bytes unchanged and still produces its two DMP notices. The verifier checks exact discovery bytes at the storage key, every page and range, and absence of DMP for para 2000.

On the pinned fresh relay, the normal discovery writers record only child locations. The full queue above is **1,302 raw SCALE bytes**, not a trie proof size, production weight or registration receipt. This control uses the ordinary guest, not the benchmark artifact; it does not measure HRMP with those wider preimages.

## Deposits with discovery at capacity

`check-hrmp-benchmarks.sh --legacy-2609-2 --deposit-limit BENCHMARK_WASM EXPECTED_SHA256` crosses the four discovery-limit setups with the paid and zero non-system deposits, at both DMP depths and both direct HRMP endpoints. Each arm uses the same auxiliary para IDs and page bodies. Native comparison checks the preimages outside discovery within each deposit setting and endpoint. The original `--deposit` mode still reproduces the no-auxiliary controls.

`--deposit-width` repeats the same comparisons with 100 distinct auxiliary IDs in the five-byte compact range verified by the ordinary guest. The update case ends with para 2000, so its original queue has 99 wide IDs and a shorter final ID (1,299 bytes). Append starts with 99 wide IDs (1,289 bytes); the saturated miss starts with 100 wide IDs (1,302 bytes). Each width group has its own empty-queue control with the same auxiliary DMP pages. Do not compare absolute proof increments as if changing auxiliary IDs left the rest of the trie unchanged.

The measured call excludes setup, including the sender reserve already present in the paid acceptance preimage. Both XCM keys are removed from the pre-read list, and both sovereign account keys remain eligible for recording. Compare paid and zero within each matched setup, then compare occupancy against its same-deposit empty control. Do not combine deltas from the separate system-peer and small-trie measurements. Samples in this diagnostic are not target-host RefTime or an upper bound on reachable location encodings.

## Timing collector canary

`check-hrmp-benchmarks.sh --legacy-2609-2 --deposit-timing-canary BENCHMARK_WASM EXPECTED_SHA256` runs the same 32 wide-ID cases with compiled, pooled copy-on-write Wasm and switches off proof recording **only** on the timing pass. The checker requires positive proof increments from the independent tracked DB pass, zero proof bytes from the timing pass and positive elapsed times. Compare its proof and DB columns against `--deposit-width` on the same guest. Timing is still a diagnostic: the printed nanoseconds are neither a release Weight nor a measurement of full extrinsic or block execution.

Each invocation uses `--repeat 1 --min-duration 0` so strict whitelist setup applies once per call. Repeat with fresh invocations; the pinned CLI's deprecated `--external-repeat` is not a repetition strategy. Target-host, clock, run-health, repeat/holdout and measurement/transfer policies belong to [reference-host Weight calibration](../../../docs/deos/actors-performance-assurance.specification.en.md#18-reference-host-weight-calibration).

## Remaining boundary

Bind a state with the intended para and its actual head/code, and replay formation and notification checks through the exact Wasm. Caller/weight coverage and the same backing-to-pruning path on the registered candidate with actual parachain handoff remain open. No stock or Atmo relay compatibility, sustained service or calibrated Weight follows.
