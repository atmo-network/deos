---
type: getting-started
title: Start Here
description: Build and inspect the DEOS runtime from source and understand the network startup restriction.
locale: en
canonical_page_id: start-here
translation_status: source
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../README.md
  - resource: ../../../../docs/deos/framework-distribution.en.md
  - resource: ../../../../web-client/README.md
  - resource: ../../../../scripts/README.md
status: stable
audience: newcomer
tags:
  - onboarding
  - getting-started
  - validation
related:
  - DEOS in 60 Seconds
  - Forking DEOS
  - Three-Layer Validation
---

# Start Here

The source distribution can build and validate the reference runtime without a local relay chain or a browser client. Starting a network is a separate operator task.

## Build and inspect the runtime

On Linux x86-64 with the source package's native build prerequisites installed, first validate the source from its root. Then build the development Wasm and export its metadata.

```bash
./scripts/setup-environment.sh framework
DEOS_TEST_PROFILE=release DEOS_TEST_TIMEOUT_MINUTES=60 \
  ./scripts/validate-local.sh framework
./scripts/03-build-runtime.sh --output "$PWD/deos-development.wasm"
./scripts/export-papi-metadata.sh \
  --wasm "$PWD/deos-development.wasm" --output "$PWD/deos.scale"
```

Choose a new Wasm output file. The exporter reads the selected Wasm's Metadata API and checks exact byte equality without falling back to native metadata. This produces a development Wasm and its metadata, not a qualified network artifact.

## Why network startup is disabled

A transfer from the relay chain can leave the principal undelivered, and messages from sibling chains can stall. The development Wasm is for local checks, not deployment. The source archive omits network launchers. Even in the full repository, Script 05 refuses startup with a prepared chain spec or diagnostic settings.

To check the restriction without starting any nodes, run `./scripts/network-assurance-local.sh --self-test` in the full checkout.

## Open the optional client

With the repository-pinned Node and npm active in your shell, the full repository can also start a standalone development client:

```bash
./scripts/setup-environment.sh client
npm --prefix web-client run papi:generate
npm --prefix web-client run dev
```

The client can open independently; live chain views require a reachable chain with compatible metadata.

## Related

- [DEOS in 60 Seconds](deos-in-60-seconds.en.md)
- [Scripts Layer](../scripts-layer.en.md)
- [Forking DEOS](../forking-deos.en.md)
- [Three-Layer Validation](../three-layer-validation.en.md)
