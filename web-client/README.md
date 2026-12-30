# DEOS Web Client

Optional, experimental SvelteKit companion and generated-wiki reader. It is not in the framework source archive or on its build and validation critical path.

The web client is **not** the protocol source of truth. It is the reference product surface that presents bounded chain state, signed actions, generated documentation, and execution feedback for the current DEOS/TMCTOL framework line.

For the full architecture contract, read [`docs/architecture.en.md`](./docs/architecture.en.md).

## Current Product Shape

The client is an on-chain-first reference UI.

It provides:

- live wallet/account selection for local dev signers and injected wallets;
- chain-backed wallet balances, bounded tracked-asset transfers, and receive-address surfaces;
- DEOS Router swap quotes and signed swap submission;
- staking views/actions for the current native `stNTVE` / `NTVE-stNTVE` launch-line model;
- governance proposal viewing, voting, advisory submission, tactical treasury invoice submission, preimage review, and runtime-upgrade relay guidance;
- automation actor, typed current-observation inspection, and system-status views from finalized canonical state;
- chart/session history and route diagnostics with explicit provenance limits;
- centralized transaction, receipt, finalization, and live-network feedback through `LogWidget`;
- generated wiki browsing from `../wiki/layers/deos` with metadata-backed navigation, aliases, graph links, page state, source provenance, and trusted markdown rendering.

The client should read as one coherent reference product, not as a sequence of intermediate refactors. Release targeting belongs in `../CHANGELOG.md` and status/roadmap surfaces, while this README describes the current workspace contract.

## Truth and Read-Model Rule

The client follows the repository-wide read-model contract:

- **canonical-chain** surfaces are bounded runtime/query/storage projections suitable for live user flows;
- **materialized** surfaces are indexed/archive/search/analytics views and must be labeled as such;
- browser realization is separate from truth class: a view may be `direct`, `session-cache`, `session-derived`, or `provider` backed.

Do not make archive/search/dashboard behavior look like canonical chain truth. If a future feature needs an indexer, model that dependency explicitly.

Actor monitoring reads finalized canonical semantic/process owners and shows current residence. Missing canonical metadata is unavailable, never an absent Actor. Eligibility API v8 retains the original unpaid reason/grace, exact debt/current shortfall, authenticated behavior episode generation, referenced caps, capped monitor values and clean-Cycle flags, distinguishing stateless policies from allocated state. Resource API v2 separately exposes new-User creation permission, machine freeze and block-local halt; missing flag metadata leaves resource data usable. Permission is not effective admission or sustainable capacity; this API exposes no capacity/admission forecast. Local SCALE and consumer checks use the [retained browser fixture](#local-development). Binding to the selected runtime Wasm, public policy admission, complete financial and resource qualification, and live RPC and rendered conformance remain separate gates.

## Architecture Boundaries

### Domain slices

- `src/lib/market/` — swap direction, quotes, execution orchestration, live price/session history.
- `src/lib/portfolio/` — balances, bounded asset projection, transfer/deposit bridging.
- `src/lib/staking/` — staking-facing contracts and UI types.
- `src/lib/governance/` — governance store, labels, payload helpers, review helpers, and UI-facing projections.
- `src/lib/automation/` — automation-facing contracts and UI types.
- `src/lib/observation/` — typed feed inspection, exact scalar formatting, freshness classification, and inspection UI.
- `src/lib/log/` — account log, live network feed, transaction progress, and receipts.
- `src/lib/wallet/` — wallet session state, signer discovery, address validation, local dev signer routing.
- `src/lib/system/` — chain snapshot, refresh ownership, endpoint/session wiring, adapter runtime context, browser persistence.
- `src/lib/wiki/` — trusted repo-local wiki markdown loading/rendering helpers and generated metadata manifest contracts.
- `src/lib/format/` — dependency-light formatting/parsing helpers such as complete-literal numeric parsers shared by domain slices.

Reusable domain contracts live with their owning slices. Do not recreate a generic `shared/` bucket.

### Adapters

- `src/lib/adapters/contract.ts` is the live aggregate UI adapter contract plus named capability interfaces.
- `src/lib/adapters/blockchain/` is the concrete PAPI-backed chain adapter implementation behind a stable facade.
- `src/lib/adapters/governance/` owns typed governance read/write providers.
- `src/lib/adapters/materialized-history/` is the explicit boundary reserved for future materialized governance/archive history providers.

Concrete adapters receive shell/session facts through `system/adapter-context.ts`; they should not import wallet stores or endpoint state directly.

### Layout and widgets

- `src/lib/layout/` owns the workspace frame, center tile tree, pane hosts, tabs, split handles, header, footer, sidebar, reserved lane specs, and mobile linearization.
- `src/lib/widgets/` owns user-facing product surfaces such as Swap, Wallet, DEOS Staking, Governance, Chart, Statistics, Automation, Log, Wiki, Account, Settings, Status, and AccountChip.
- Reserved edge lanes are developer-configured shell zones, not user-reorderable economic panes.
- Widgets should adapt to pane width/height and keep the main action readable before exposing secondary diagnostics.

### UI Kit

`src/lib/ui/` is the local UI Kit. Its local contract is documented in [`src/lib/ui/README.md`](src/lib/ui/README.md). It owns reusable presentation primitives and safe interaction defaults:

- `Button`, `IconButton`, `SelectableTile`
- `Card`, `SectionCard`, `StatCard`, `DetailRow`, `Notice`, `Badge`
- `TextField`, `NumberInput`, `TextArea`, `SelectField`
- `PopoverPanel`, `SidePanelDialog`, `ReadModelBadge`, `Sparkline`
- `class.ts` and `format.ts`

UI Kit primitives stay foundation-only and must not import product domains. Repeated raw controls should graduate into UI Kit instead of being rebuilt inside widgets. Numeric domain inputs should validate complete literals before conversion; token amount controls use the shared strict token parser/formatter in `src/lib/ui/format.ts`, while non-token numeric domains use complete-literal helpers from `src/lib/format/numeric.ts`.

### Domain DAG

`domain-dag.json` is the client-local architecture gate. It checks:

- local import cycles;
- missing ownership headers;
- forbidden reach-through edges;
- generic shared-bucket drift;
- widget-to-concrete-adapter imports;
- UI-kit-to-domain imports;
- calibrated widget size/callback surface pressure.

Surface-pressure warnings are triage signals, not folder-theater mandates.

## Generated Wiki Boundary

The accepted [Wiki Publication and Embedding Contract](../docs/deos/wiki-publication.contract.en.md) assigns all Wiki rendering, navigation, localization, semantic-layer filtering, search and graph traversal to the independently deployable DEOS EN/RU website. The framework selects no downstream brand or hosting origin. If embedding is explicitly prioritized, the web-client's target responsibility is only a configured trusted-origin iframe and its lifecycle in the tiling layout. It must not maintain a second Wiki frontend.

The current `WikiWidget` is still the legacy direct renderer of repo-local generated wiki markdown from `../wiki/layers/deos`; the [public DEOS Wiki](https://atmo-network.github.io/deos/) is built by the [Wiki domain](../wiki/README.md) and iframe migration is deferred. Follow-up work is tracked in [`../BACKLOG.md`](../BACKLOG.md), without delaying higher-priority framework work. The implementation below describes that existing renderer, not acceptance of the successor site/embed. Do not remove it or its dependencies until the replacement works and all remaining consumers have been checked.

The wiki is trusted reviewed repository content, not arbitrary user input. The Wiki domain validates `wiki/layers/deos/` as a strict OKF v0.2 bundle and rejects raw HTML blocks, dangerous URL schemes, inline DOM event handlers, and malformed frontmatter before generated content is retained. The client consumes that reviewed output without depending on the Wiki site renderer. `npm run test:wiki-relations` checks the legacy widget's Russian copy and relation rendering against the reviewed corpus and shared language rules.

The widget consumes:

- `../wiki/layers/deos/_meta/navigation.json`
- `../wiki/layers/deos/_meta/aliases.json`
- `../wiki/layers/deos/_meta/graph.json`
- `../wiki/layers/deos/_meta/state.json`
- `../wiki/layers/deos/_meta/locales.json`

## Local Development

Install dependencies and start the dev server:

```sh
npm install
npm run papi:generate
npm run dev
```

`npm run validate` runs PAPI generation from the committed `.papi/metadata/deos.scale` snapshot before checking client types. This **SDK 2611 native-only preparation** fixture includes Actor admission errors and widened Governance power. Regenerating descriptors from it does not bind the browser to the SDK 2612 Wasm.

When runtime query/view surfaces change, first qualify affected numerical/resource owners, then build and export one current-source cohort:

```sh
../scripts/03-build-runtime.sh
../scripts/export-papi-metadata.sh --wasm /absolute/path/to/runtime.wasm --output "$PWD/.papi/metadata/deos.scale"
npm run papi:generate
```

To inspect native source metadata separately, keep the diagnostic export outside the committed browser fixture.

```sh
../scripts/export-papi-metadata.sh --native-only \
  --output template/target/rc-source-preparation/deos.scale
```

That native-only output is preparation, not Wasm equality or production acceptance. Historical Wasm/metadata cohorts retain their original applicability in the SDK integration owner; source preparation must not relabel them or promote unqualified numerical owners.

When replacing the committed snapshot, regenerate the dependent ABI and ingress projections.

```sh
npm run generate:actors-abi
npm run generate:ingress-evidence
```

The package-owned `fee_envelope_vectors` and runtime-owned `actor_cost_vectors` examples also bind the metadata hash. The runtime cost producer requires explicit native-only model capacity, not production User admission:

```sh
cd ../template
SKIP_WASM_BUILD=1 cargo run --locked -p deos-runtime \
  --features benchmark-authority-scaffolding --example actor_cost_vectors -- \
  ../web-client/src/lib/automation/actors-cost-vectors.json
```

Do not add `runtime-benchmarks`: ordinary/default and combined benchmark profiles refuse generation before artifact writes. Format 2 explicitly records native-model capacity, unqualified production admission and unqualified physical prices. The public permission setter is used only inside isolated fixture state; production configuration is unchanged. The vector owners are checked through their matching routes in the optional `actors-assurance.sh` gate after the qualified production cohort is available.

Default metadata export requires an existing current production-profile Wasm and compares native bytes with its actual Metadata API before writing. Use `--wasm PATH` for explicit code or `--native-only` only for labelled source preparation. Descriptor generation does not by itself qualify runtime admission, resource bounds or live RPC.

PAPI reads the local metadata file configured in `.papi/polkadot-api.json`. When descriptors change, the installed CLI regenerates their local package and invokes the detected package manager's `install`; this may update `node_modules` and the client lockfile. An offline artifact gate must account for that nested install and require cached dependencies, rather than treating code generation as a file-only operation. Review any lockfile delta as part of the artifact binding; it does not authorize unrelated dependency upgrades.

For local native-staking demos, regenerate the chain spec with current runtime presets, start the local network, then run:

```sh
../scripts/seed-web-client-state.sh
```

That script is local-dev-only.

Optional browser-open mode:

```sh
npm run dev -- --open
```

## Validation

Use the smallest meaningful validation first. For full client validation, run:

```sh
npm run validate
```

That command runs Prettier, deterministic Actors contract-artifact regressions, Governance source-codec/presentation tests, Svelte checks, and the production build. Use `npm run test:governance` for typed-failure labels, the CID/account Invoice source vector, capability refusal and target/actual/capacity receipt rows. Invoice authoring stays unavailable when metadata lacks the queryable CID bound; local format checks are not full runtime CID/treasury admission. These checks do not establish deployed metadata/SCALE, live RPC or rendered conformance. Use `npm run test:automation` for focused metadata/SCALE artifacts, structural diffs, state-pinned amount resolution, Weight/fee separation, forecast staleness, local task rollback, Continuation cursors, donation sensitivity, exact Actors call/origin composition, and matching-Wasm provenance-gate fixtures. For source preparation, `DEOS_ACTORS_TEST_METADATA_PATH=/absolute/path/native.scale npm run test:automation` supplies one explicit native metadata fixture without replacing committed artifacts. Generated ABI/normative checks still inspect their authoritative committed bindings; a native codec pass does not establish runtime admission, Wasm execution or production resource qualification. Domain DAG audits may inspect this workspace, but client validation does not depend on agent Skills.

## Production Build

```sh
npm run build
npm run preview
```
