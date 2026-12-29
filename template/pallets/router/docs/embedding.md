# Embedding DEOS Router

## Host Contract

An independent runtime configures native and fungible ledgers plus host-owned adapters for TMC minting, single-pool XYK execution, fee routing, and directional price observations. The host also supplies governance origin, bounded constants, account identities, production weights, and benchmark setup.

The Router does not require DEOS Actor accounts or concrete DEOS market policy. A host may use any account topology and adapters that preserve the public traits and transactional facts.

## Required Guarantees

- `AssetConversionApi` identifies and executes exactly one canonical physical-ledger pool per call and reports full-balance reserves.
- `PoolLifecycleApi` atomically owns permissionless underlying creation, actual LP verification, reverse binding, required observation topology, and rollback.
- The host call filter denies raw XYK swaps and raw pool creation so Router fee and lifecycle policy cannot be bypassed.
- Execution reports measured recipient output and, for exact output, measured caller spend.
- `TmcInterface` reports recipient allocation rather than total issuance.
- `FeeRoutingAdapter` participates in the Router transaction.
- `PriceOracle` validates directional references and publishes pre-execution observations.
- `MaxLpPairs` bounds the reverse LP index.
- `LpPairIntegrity` optionally reconciles both pool/index directions, LP assets, physical-pair uniqueness, required observation topology, cardinality, and genesis admission; use `()` only when the host has no such cross-pallet topology.
- `WeightInfo` covers the host's worst-case bounded execution. The packaged `SubstrateWeight` and `()` are hand-written placeholders. Generate weights for your runtime. Include synchronous fee and distribution consequences even on later rollback. Override `swap_exact_output` only with a bound covering both exact-output XYK classes and their hooks; the default reuses `swap`.

## Evidence

The unpublished fixture crate (`template/pallets/router/embedding-runtime/` in Framework, outside the pallet crate; [source snapshot](https://github.com/atmo-network/deos/tree/1f2c7730e351659306509ac94e1582aad0f0f4a3/template/pallets/router/embedding-runtime)) compiles the pallet with local TMC, XYK, fee-routing and Oracle adapters, without `deos-runtime` or `pallet-deos-actors`. FRAME's generic block and unchecked extrinsic types allow the same composition under `std` and guest `no_std`.

Run from the repository's `template/` workspace. The guest check also requires the `wasm32v1-none` target and a Wasm-capable C compiler and archiver.

```bash
cargo check -p pallet-deos-router-embedding-fixture --all-features
cargo clippy -p pallet-deos-router-embedding-fixture --all-targets --all-features -- -D warnings
CC_wasm32v1_none=clang AR_wasm32v1_none=llvm-ar RUSTFLAGS='--cfg substrate_runtime' \
  cargo check --locked -p pallet-deos-router-embedding-fixture \
  --no-default-features --target wasm32v1-none
```

Package tests own reusable behavior. Concrete DEOS pools, Oracle wiring, Actor policy, fees, runtime weights, and rollback evidence belong to the root integration surfaces and runtime tests.
