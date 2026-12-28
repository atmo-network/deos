# Tools

Independent validation workspaces outside the parachain runtime graph. Each owns or reproducibly stages its manifest, locked dependency graph and patch table.

| Tool | Purpose | Local patches |
| --- | --- | --- |
| [`pvf-validation`](https://github.com/atmo-network/deos/blob/main/template/tools/pvf-validation/README.md) | Offline acceptance of exported PVF fixtures through the SDK `ValidationHost` and real, version-checked prepare and execute workers. It is not a node, relay client, benchmark or production certificate. | All active patches are shared packages from [`../vendor`](../vendor/README.md), including `str0m-openssl` 0.7.0 |
| `deos-bounded-dmp` (full checkout at `deos-bounded-dmp/README.md`) | Offline Rococo formation, signed sender and relay Wasm diagnostics. The 2612 source profile has its own native, producer and body-host manifests. Historical checks retain their original selection. | The staged relay applies version-specific formation corrections. Its 2612 body host uses shared `crypto-bigint`. |

The PVF host pins the exact `polkadot-stable2612` tag (`polkadot-sdk` revision `a0a6e984…`). Its dependency graph includes client-side networking and database crates that the runtime workspace never builds. That is why most security backports in `../vendor` serve only this tool.
