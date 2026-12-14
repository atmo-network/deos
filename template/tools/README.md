# Tools

Independent validation workspaces outside the parachain runtime graph. Each owns or reproducibly stages its manifest, locked dependency graph and patch table.

| Tool | Purpose | Local patches |
| --- | --- | --- |
| [`pvf-validation`](https://github.com/atmo-network/deos/blob/main/template/tools/pvf-validation/README.md) | Offline acceptance of exported PVF fixtures through the SDK `ValidationHost` and real, version-checked prepare and execute workers. It is not a node, relay client, benchmark or production certificate. | Shared packages from [`../vendor`](../vendor/README.md), plus `tracing-subscriber` 0.3.19 from its own `vendor/` |
| `deos-bounded-dmp` (full checkout: `deos-bounded-dmp/README.md`) | Offline native Rococo formation checks and pinned relay Wasm diagnostics. The separate `wasm-call.toml` executor stages a checked lock from the template lock; it is not the operational node. | `formation.patch` in the staged relay `polkadot-runtime-parachains` package; `native-check.toml` pins consumers and `check-native.sh` verifies the temporary lock. |

The PVF host pins an exact SDK tag (`polkadot-sdk` revision `9448fe4f…`). Its dependency graph includes client-side networking and database crates that the runtime workspace never builds. That is why most security backports in `../vendor` serve only this tool.
