# Tools

Independent validation workspaces outside the parachain runtime graph. Each owns or reproducibly stages its manifest, locked dependency graph and patch table.

| Tool | Purpose | Local patches |
| --- | --- | --- |
| [`pvf-validation`](https://github.com/atmo-network/deos/blob/main/template/tools/pvf-validation/README.md) | Offline acceptance of exported PVF fixtures through the SDK `ValidationHost` and real, version-checked prepare and execute workers. It is not a node, relay client, benchmark or production certificate. | All active patches are shared packages from [`../vendor`](../vendor/README.md), including `str0m-openssl` 0.7.0 |
| `deos-bounded-dmp` (full checkout: `deos-bounded-dmp/README.md`) | Offline native Rococo formation checks and pinned relay Wasm diagnostics. Separate 2609 and 2611 body-host manifests derive checked locks from a template lock; neither is the operational node. | Version-specific formation overlays patch the staged parachains crate. The 2611 body host uses shared `crypto-bigint` via `wasm-call-2611.toml`. |

The PVF host pins the exact `polkadot-stable2611` tag (`polkadot-sdk` revision `ab6dc252…`). Its dependency graph includes client-side networking and database crates that the runtime workspace never builds. That is why most security backports in `../vendor` serve only this tool.
