# DEOS correction in `cumulus-pallet-xcmp-queue 0.36.0`

Vendored from crates.io `cumulus-pallet-xcmp-queue 0.36.0` (archive SHA-256 `0e165caf2dac491d5e839f2616761a972939bcbff8d873902529d89d98770b6f`). The manifest, lock and generated weights are unchanged. The production patch is in [lib.rs](src/lib.rs); [tests.rs](src/tests.rs) and [benchmarking.rs](src/benchmarking.rs) carry regression and diagnostic changes.

## Correction

The published Simple decoder charged its base with `try_consume` but settled the byte-scaled extra with `consume` after decoding. The enqueue path also used `consume` after batch selection, even when the default empty footprint still cost more than the remaining allowance. Both sites now use `try_consume`. Failure yields `TakeXcmError::OutOfWeight` or `has_out_of_weight_msgs`, respectively. This keeps reported consumption within the allowance; it does not prepay decoding or footprint discovery.

The batch search is unchanged. After settling the quote, `enqueue_xcmp_messages` calls the queue only for a positive selected count. Even an empty iterator can enter Message Queue's ready-ring logic and publish a book without pages. An empty footprint can cost zero at a cold position but carry a position charge at an existing tail.

The published handler allowed partial processing on the first page. Now any Weight shortfall in `handle_xcms_page` or `handle_signals_page` returns `RetryPage`, rolling back storage inside that page transaction, including earlier batches. The handler stops before counting the refused page; previously completed pages still count. Meter consumption and Double-format negotiation before the transaction are not rolled back. Unknown formats, blobs and drop-threshold decisions are not converted into Weight retries. Progress requires a sufficient allowance and reoffer by the caller.

## Evidence

- `xcm_handling_rolls_back_first_page_on_out_of_weight` checks Simple and Double refusal and funded retry. `first_signals_page_out_of_weight_is_retained_not_counted` checks an unfunded first Suspend; `handling_signals_rolls_back_on_out_of_weight` checks rollback within a later signal page. The 46-test result used an isolated workspace with restored test dependencies, not the published manifest alone.
- The [runtime controls](../../runtime/src/tests/actors_integration_tests.rs) separate decoder extra refusal (`xcmp_decoder_extra_can_exceed_the_reserved_allowance`) from an unaffordable empty footprint at a nonzero append position (`xcmp_enqueue_empty_footprint_settles_fallibly_at_boundary`). The latter tests each axis one unit short and includes a fitting batch.
- `xcmp_decoder_charge_can_exceed_the_declared_fixed_component` extrapolates the [decoder slope](src/weights.rs) beyond its 0–92 benchmark range: 65,536 × 44,593 = 2,922,446,848 ps, exceeding the 350,000,000 ps margin by 2,572,446,848 ps. This is formula arithmetic, not measured page cost or evidence of an admitted packet.
- `xcmp_empty_forwarded_prefix_does_not_publish_empty_book` checks the cold refused page's final state. Page rollback can mask an empty enqueue call; the no-call guarantee follows from the positive-count branch, not from that post-state alone.

## Signal diagnostics

The benchmark-only additions in [benchmarking.rs](src/benchmarking.rs) preserve both upstream signal controls. Each extra fills `MaxActiveOutboundChannels` with distinct peers and checks the encoded maximum before the marked signal decode and helper call. The reference runtime uses 128 entries (2,306 bytes). Verification compares the ordered vector and target page after the call.

| Extra | Target | Expected result |
| --- | --- | --- |
| `suspend_channel_full_tail` | Last, active | Suspended, page retained |
| `resume_channel_full_remove_tail` | Last, suspended and empty | Removed after full search |
| `resume_channel_full_remove_head` | First, suspended and empty | Removed with all successors shifted |
| `resume_channel_full_retain_tail` | Last, suspended with a page | Active, page retained |

These are storage fixtures, not a relay history or a complete handler benchmark. Preserve equivalent coverage when retiring the patch; no production Weight changes follow from the extras.

## Bootstrap refusal diagnostics

Four separate extras call `XcmpMessageHandler::handle_xcmp_messages` with one first page and zero Weight. Setup requires a nonzero cold enqueue charge and an empty sender queue. Before recording, the selected decoder must recover exactly one `ClearOrigin` message from the wire with a fresh unlimited meter. Verification requires zero pages counted, zero debit, the exact ordered status below and an unchanged empty footprint; the refused first page is not treated as processed.

| Extra | Original | Expected status |
| --- | --- | --- |
| `refuse_double_full_tail` | Full, sender last | Only the sender's opaque-support bit is set |
| `refuse_double_last_slot` | One free slot, sender absent | Append an active entry with opaque support |
| `refuse_double_full_miss` | Full, sender absent | Write the same vector back without inserting |
| `refuse_simple_full_tail` | Full, sender last | No status access |

Double negotiates before the page transaction. All four include format handling and the cold bootstrap refusal, not successful delivery or a retryable suffix; none advances the processed count. Check status access separately from the verified post-state: equality alone cannot distinguish the full miss from Simple.

## Retirement

Before retirement, verify both fallible settlements, no empty queue publication, and transactional refusal without counting the first or a later unaffordable XCM or signal page. Re-derive the regression cases against the replacement, including any justified alternative refusal mechanism.
