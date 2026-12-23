# DEOS correction in `cumulus-pallet-xcmp-queue 0.36.0`

Vendored from the published `cumulus-pallet-xcmp-queue 0.36.0` with two fallible-settlement corrections and a zero-message enqueue guard. The
package name and version stay those of the release.

## Correction

`take_first_concatenated_xcm` charges the decoder base through `WeightMeter::try_consume`, then
settled the byte-scaled extra through `WeightMeter::consume`. `consume` only saturates and
`debug_assert!`s, so a page that could not pay for its decided message still reported more weight
than the allowance the handler was invoked with — the runtime reserved `ReservedXcmpWeight`
(189,710,917,704 ps) expecting the handler never to exceed it, and a page can exceed the fixed
component's only margin by up to 2,922,446,848 ps (2.6 ms).

The correction settles the extra through `try_consume` and returns `TakeXcmError::OutOfWeight`, so
the page is retried or dropped under the existing retry policy instead of over-reporting. The batch
enqueue search is unchanged.

A second site carries the same defect: when no batch fits, `search_best_by` returns an empty
footprint and the enqueue attempt still charged its base through `consume`, tripping the SDK meter.
That settle is fallible too and drops the batch with `has_out_of_weight_msgs` when it cannot pay. If no message fits, it must not call the queue with a zero-sized iterator: that still enters Message Queue's ready-ring logic and publishes an empty book without pages. The guard skips the queue call when `msgs_count` is zero and preserves the zero-weight empty settlement and the out-of-weight result.

Audit (pass 43): no saturating `meter.consume` remains in this crate; every weight settlement on a
path reachable from `handle_xcmp_messages` or the enqueue path is a `try_consume` whose failure has a
defined outcome (refuse the page, refuse the signal, or drop the batch).

## Evidence

- `xcmp_decoder_extra_can_exceed_the_reserved_allowance` is the guard: it funds the bootstrap and
  the decoder base plus one picosecond, delivers a payload whose extra cannot fit, and fails if more
  than the allowance is reported.
- The `xcmp_` slice (9 tests) and the whole `automatic_mq` module (27 tests) pass with the
  correction installed.
- `xcmp_decoder_charge_can_exceed_the_declared_fixed_component` keeps the arithmetic visible: a full
  65,536-byte page charges 2,922,446,848 ps of decoder weight against a 350,000,000 ps margin.
- `xcmp_empty_forwarded_prefix_does_not_publish_empty_book` supplies a cold prefix with a zero-message
  batch and verifies no ready head, book, page, event or invalid try-state exists after dispatch.

## Retirement

Retire this package when the selected SDK line settles **both** installed sites through fallible
checks itself — the byte-scaled decoder extra in `take_first_concatenated_xcm` and the enqueue base
reached when no fitting batch is available — and does not publish a page-less book for an empty
selection, or when upstream supplies a justified different refusal shape for each shortfall;
re-derive the guard witnesses against that source before removing any site.
