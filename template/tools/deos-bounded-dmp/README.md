# deos-bounded-dmp: relay DMP formation

This is the source overlay and native conformance check for the controlled fresh-genesis relay qualification target. It is not a stock `rococo-local` preset, a launchable ChainSpec or a DEOS parachain runtime patch. Destination para 2000 has independent limits: each body must contain 1–105,467 bytes of encoded DMP payload and at most 33 bodies may remain pending. A tighter host configuration still applies. Source selection alone establishes neither the profile's Wasm/genesis identity nor the joint DEOS system reserve.

## Relay changes

`formation.patch` applies to the pinned SDK `9448fe4f252936d241b8d2663506813b884f94f3` in a separate clean checkout (`git apply --unidiff-zero --check` first). The three input files match the published `polkadot-runtime-parachains 30.0.0` crate byte for byte. Never apply the patch to an arbitrary SDK revision; the zero-context patch requires exact base files. The native route verifies the source archive before applying it.

- Ordinary DMP validation and final enqueue share the size/depth check before any queue or MQC write. Depth uses the existing per-destination queue length. No second stored counter, queue or head is added. Low-level append helpers are private to the DMP module family; legacy page import and benchmark setup are not admitted ingress on the fresh production profile.
- Direct enqueue, the Root XCM wrapper and the actual `WithUniqueTopic` child router all end in DMP. Router validation is not a reservation: delivery rechecks current capacity.
- HRMP open, accept and close now propagate a failed required notification for the controlled destination. Each lifecycle helper is transactional so refusal cannot leave a deposit, channel request, queue or orphaned MQC change. Outer dispatch must still roll back earlier work in a compound call. The transactional execution cost has **not** been rebenchmarked.

## Run the native check

From the repository root, with the Cargo registry archives and resolved graph cached:

```bash
CARGO_TARGET_DIR="$PWD/template/target" CARGO_BUILD_JOBS=6 \
  template/tools/deos-bounded-dmp/check-native.sh \
  "$HOME/.cargo/registry/cache/index.crates.io-1949cf8c6b5b557f"
```

The script unpacks verified source in a temporary directory, derives the native harness lock from the shipped `rococo-runtime 40.0.0` lock and checks its exact digest before testing. An unavailable or different lock is not accepted. The subject is the patched native `rococo_runtime::Runtime` with its real DMP, HRMP, XCM router and sudo dispatch, in test externalities. Both paras and version mappings are prepared; the DMP queue starts empty. No joint block or network is started.

| Path | Positive and negative controls |
| --- | --- |
| Direct, sudo, child router | A 105,467-byte body succeeds on empty and in slot 33. A 105,468-byte body is refused twice on empty. A 34th valid body is refused; freeing one slot admits the same body exactly once. |
| Previously validated router ticket | Validation at depth 32, fill the last slot, refusal at delivery, free one slot and retry with the same message. |
| System notifications: open, accept, close | Use the actual fixed-format notification, not artificial padding. At full depth the enclosing transition fails. After freeing a slot the exact notification lands in slot 33. Repeating the committed transition cannot append a duplicate. |
| Compound sudo channel establishment | The second notification meets a full controlled queue. Refusal must restore both histories and all lifecycle state. Retry appends one expected message and one hash-chain link at each destination. |

Every refusal compares ordered bodies, MQC head and the V1 state root. Each successful append compares the complete ordered result and independently computes the next MQC from the old head, relay height and body hash. Slot release uses the relay's actual page-pruning primitive as a fixture; it does not exercise candidate inclusion, prove parachain custody or authorize pruning on a live relay.

## Remaining boundary

The full profile still requires an exact relay Wasm and raw fresh genesis binding, exclusion of legacy data, deployed caller/weight coverage and the matching parachain candidate. Native tests do not establish stock or Atmo relay compatibility, sustained service or any calibrated Weight.
