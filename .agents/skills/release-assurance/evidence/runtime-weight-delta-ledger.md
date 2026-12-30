# Runtime Weight Delta Ledger

## Comparison

The baseline is `v0.7.30` at `1f2c7730e351659306509ac94e1582aad0f0f4a3`. The candidate uses the `0.7.31` workspace sources under `template/runtime/src/weights`.

The comparison covers 208 baseline and 208 candidate pallet methods. RefTime excludes the database terms. ProofSize uses the generated estimate. Each formula retains the fixed term and the slopes of its named parameters.

All compared pallet formulas match.

## Source identity

Digests cover the complete Rust files, including support modules, signatures and annotations. Review every changed file even when its formulas match.

| Source | Baseline SHA-256 | Candidate SHA-256 |
| --- | --- | --- |
| `block_weights.rs` | `64b68e8110904df65ba3021a881bd55da70de934b217b282c696558e3d4b25ef` | Identical |
| `extrinsic_weights.rs` | `02caf8d9a9cd273e594731ac1f9a40a8e236db25b105721bf2e28d9387350377` | Identical |
| `mod.rs` | `5925be3347b12d04cc08bde88aeab7ff9a62f2f157b8ccbe920d5903c9d94002` | Identical |
| `pallet_asset_registry.rs` | `eb7dc919bb5d304b8b9ca25aac214ca3eeab31ca9a6e766975ddf15176698501` | Identical |
| `pallet_deos_actors.rs` | `21f23afdebd532a71b4ca6e11098087b7658778ea57870969a24071f8de704f6` | Identical |
| `pallet_deos_router.rs` | `96e78ed492a49ff76b2f88318d46c132c9b734170ac49ce65d68062a78bc9ed1` | Identical |
| `pallet_governance.rs` | `9292008ba50d544996ef9bf9ab49da595d30e0e13e004eb70c3b82966d192070` | Identical |
| `pallet_oracle.rs` | `d194756ba5f0934f62d36100bc532044085d1465798ccb080419c957130731ba` | Identical |
| `pallet_session_rotation.rs` | `9ee43c4dbb78b8f5991c6475973a9820bbc8d975e19ec6ba7b3a9f3063f75650` | Identical |
| `pallet_staking.rs` | `20f70a3eb771b9f8404a4a36aeaaa57d8389ac8e0cb3c71e7b2b1d40804784f6` | Identical |
| `pallet_tmc.rs` | `d2a7b3d09ede444eb9f5a9026c02c110fbd6dd2ef03c5eca4366f91c94aa4570` | Identical |
| `pallet_xcm.rs` | `7038739165f787fd481fb35cabf9537f9c641f42c833f95257fbcd9735cd4ee8` | Identical |
| `paritydb_weights.rs` | `c549a03a41ba6ff9c115edc870127a81d7f7280f48cc79c863062be935a3edda` | Identical |
| `rocksdb_weights.rs` | `bd0d54864d7997517155ba636de8082fb010ecb1241c1ad522aef6301d49bcd3` | Identical |

## Reproduction

Run `./.agents/skills/release-assurance/scripts/weight-delta-ledger.sh` to regenerate. Use `--self-test` for the comparison fixtures and `--check` for freshness.

This source comparison establishes neither pricing coverage nor artifact identity. Verify the benchmark runtime and final production Wasm separately.
