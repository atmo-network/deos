# DEOS

**Build a protocol economy, not a runtime from scratch.**

The Deterministic Economic Operating System is a FRAME framework for on-chain automation, asset routing, issuance, staking, governance and observations. Start with the reference runtime or embed individual pallets. Your fork decides the [economics, identities, authorities and rollout policy](docs/deos/framework-instance.contract.en.md).

**[Read the DEOS Wiki (EN / RU)](https://atmo-network.github.io/deos/)** · [Build from source](#build-and-validate) · [Embed a pallet](#configure-or-embed)

> **Source and development only.** Build, test and export metadata without starting a network. The archive excludes network launchers. The full checkout refuses Zombienet startup and upgrade submission, even with prepared inputs. Do not deploy the development Wasm: [inbound transfer limitations](docs/deos/framework-distribution.en.md#network-launch-exclusion) remain.

## What is included

- **On-chain mechanisms:** [DEOS Actors and the other FRAME pallets](template/pallets), [shared primitives](template/primitives), and their specifications and embedding fixtures.
- **A working reference composition:** The [runtime](template/runtime) brings those mechanisms together with development genesis presets and regression tests. [TMCTOL](simulators/tmctol/) is the reference economic model, not a kernel requirement.
- **Tools and dependencies.** [Project scripts](scripts/README.md) cover validation, Wasm, metadata and source preparation. See the [SDK backports](template/vendor/README.md), [independently locked PVF Host](template/tools/README.md), [license](LICENSE) and [third-party notices](notices/README.md).

The [framework documentation](docs/deos/README.md) indexes contracts and integration guides. [DEOS Vision](docs/deos/vision.strategy.en.md) explains design priorities. The [documentation map](docs/README.md) shows where to add a fork’s own contracts.

See [CHANGELOG.md](CHANGELOG.md) for changes in this source. Contributors can follow the current [backlog](https://github.com/atmo-network/deos/blob/main/BACKLOG.md) and [project protocol](https://github.com/atmo-network/deos/blob/main/AGENTS.md) on `main`. These links track the full repository.

## Build and validate

**Prerequisites:** Linux x86-64, Bash 4.3+, Rustup, Python 3.11+ with `tomllib`, and [the pinned Node version](.node-version). Install a C/C++ toolchain with `make`, Perl (`FindBin` and `IPC::Cmd`), `pkg-config`, OpenSSL development libraries, `protoc`, `ripgrep`, `jq`, GNU coreutils/tar and Git for Cargo dependencies. Guest checks use `clang` and `llvm-ar` by default; override them with `CC_wasm32v1_none` and `AR_wasm32v1_none`.

**1. Validate the source.** The framework profile needs neither frontend npm packages nor installed Skills. Toolchain and locked dependency acquisition may use the network.

```bash
./scripts/setup-environment.sh framework
DEOS_TEST_PROFILE=release DEOS_TEST_TIMEOUT_MINUTES=60 \
  ./scripts/validate-local.sh framework
```

**2. Build the development Wasm and export its metadata.** The build uses the production compiler profile, not production-qualified weights. Metadata export calls the Wasm's Metadata API, checks byte equality and refuses native fallback; `--native-only` prepares a schema separately and does not verify Wasm correspondence.

```bash
./scripts/03-build-runtime.sh --output "$PWD/deos-development.wasm"
./scripts/export-papi-metadata.sh \
  --wasm "$PWD/deos-development.wasm" --output "$PWD/deos.scale"
```

## Configure or embed

**Fork the runtime** when you want a composed instance. Start with the [reference runtime guide](template/README.md), then adjust the [runtime configuration](template/runtime/src/configs) and [genesis presets](template/runtime/src/genesis_config_presets.rs). The scripts select `development` or `local_testnet` without overriding economic policy or authorities.

**Embed a pallet** when you want one mechanism in your own runtime. The [Router embedding guide](template/pallets/router/docs/embedding.md) and its [fixture crate](template/pallets/router/embedding-runtime) show a host with its own assets and routing policy, without the DEOS runtime.

```bash
SKIP_WASM_BUILD=1 ./scripts/ci-local.sh --only tests \
  --package pallet-deos-router-embedding-fixture
SKIP_WASM_BUILD=1 RUSTFLAGS='--cfg substrate_runtime' \
  CC_wasm32v1_none=clang AR_wasm32v1_none=llvm-ar \
  ./scripts/ci-local.sh --only check --package pallet-deos-router-embedding-fixture \
  --no-default-features --target wasm32v1-none
```

## Demonstrated and unavailable capabilities

See the [framework distribution and support guide](docs/deos/framework-distribution.en.md) for the exact scope.

- **Source:** Framework validation supports development; it does not renew the historical Root and Host source-bound security decisions.
- **Execution.** The [runtime replay checks](template/README.md#named-genesis-parity) compare native and Wasm execution. Separate local workers verified [genesis candidates](docs/deos/actors.integration.en.md#parent-identity-at-first-service) and [prepared signed Assets blocks](docs/deos/actors.integration.en.md#assets-ledger-and-signed-transfer) on both presets. Relay ancestry and production operation remain unverified.
- **Network:** Chain-spec generation requires a separately approved builder. Supplying a prepared chain spec does not enable network startup.

## Optional browser and Wiki workspaces

These workspace links follow `main` in the full repository.

- **[Experimental browser client](https://github.com/atmo-network/deos/tree/main/web-client):** Uses framework metadata through its optional PAPI descriptor workflow. Setup, validation and advisory results are separate from the framework's.
- **[Wiki workspace](https://github.com/atmo-network/deos/tree/main/wiki):** Owns the bilingual corpus and standalone mdBook site. Run `./scripts/validate-local.sh wiki` in the full repository to validate it without framework builds.

These links open the current workspaces in the full repository. Neither workspace is in the framework source archive.
