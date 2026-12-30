# Governance: Bounded Participation and Proposal Lifecycle Architecture

> Contract layer: [`specification.en.md`](./specification.en.md)
>
> **On-Chain Namespace**
>
> - Pallet: `pallet-governance`
> - This pallet is state-only in the current runtime: it does not own a pallet-derived sovereign account
> - Current runtime type bindings:
>   - `DomainId = AssetId`
>   - `WinningVoteItemId = u32`
>   - `Epoch = BlockNumber`
> - Admin origin: `Root`

## Executive Summary

`pallet-governance` is the live bounded governance kernel in the current DEOS reference runtime. It exports governance-owned participation memory without calling into or scheduling downstream reward settlement.
It serves two coupled but distinct roles:

1. `participation-memory kernel`
   It tracks bounded rolling winning-vote memory per `(domain, account)`, cumulative participation plus proposal-authorship totals for GovXP inputs, and exports a normalized `governance_participation_coefficient(domain, account)` plus raw GovXP counter inputs
2. `proposal lifecycle kernel`
   It provides a bounded active proposal, ballot, resolution, rejection, auto-finalization, and recent finalized-outcome surface

The pallet is intentionally not a maximal governance platform.
It is a bounded runtime component whose main architectural job is to turn governance outcomes into sparse, queryable participation memory without unbounded storage growth.

## Architecture Overview

### Design Principles

1. `Participation coefficient stays winning-memory-first`
   The exported governance participation coefficient is based on counted winning outcomes rather than raw vote count or mere turnout, while monotonic participation/authorship totals remain separate GovXP inputs
2. `Bounded everywhere`
   live memory, per-epoch item sets, per-call account sets, active proposals, maturity buckets, finalized-outcome retention, and expiry servicing are all bounded
3. `Runtime-as-Config`
   lookback width, per-epoch caps, vote weight, voting period, threshold, turnout floor, and retention are runtime policy, not pallet constants
4. `Proposal lifecycle as participation ingress`
   proposal handling feeds bounded participation memory through a real lifecycle rather than leaving outcome accounting at manual admin injection forever
5. `Recent observability over archival accumulation`
   active tallies, resolution-state, unified status, and recent finalized outcomes are queryable, but finalized history expires

### System Architecture

```mermaid
graph TD
    Admin[Root / Governance] -->|submit_proposal| Active[Active proposals]
    User[Signed voter] -->|cast_vote| Ballots[Bounded ordinary + protection-track sets]
    Admin -->|resolve_proposal / reject_proposal| Active
    Admin -->|record_winning_vote*| Memory[Winning-vote memory]

    Active -->|maturity epoch| Buckets[ProposalMaturityBuckets]
    Buckets -->|on_initialize| Resolve[Resolve or reject from current votes]
    Resolve --> Outcomes[Finalized outcomes]
    Resolve --> Memory

    Memory --> Coeff[governance_participation_coefficient(domain, account)]
    Coeff --> Runtime[Runtime adapter reads at snapshot boundary]

    Expiry[Expiry buckets] -->|on_initialize| Memory
    OutcomeExpiry[Finalized outcome expiry buckets] -->|on_initialize| Outcomes
```

## Architectural Layers

### 1. Winning-vote memory

This is the original core of the pallet.
Per `(domain, account)` the pallet stores a bounded sliding window of winning items:

- Indexed by epoch slots
- Each slot stores bounded `item_id`s
- The window keeps a rolling sum
- Zero-sum windows are evicted from storage

This is the source of exported governance reward weight.

### 2. Resolution-once memory

The pallet also keeps a domain-level `WinningVoteResolutionWindow`.
Its job is different:

- Stop the same `(domain, item_id)` from being ingested twice within the live lookback horizon
- Support bounded non-origin ingestion helpers safely
- Keep manual and proposal-driven reward-memory ingress consistent

This is the "count one resolved item once" guardrail.

### 3. Active proposal lifecycle

A later layer adds real proposal state:

- `submit_proposal(domain, item_id, proposer, cadence_mode, payload_kind, payload_hash)`
- `cast_vote(domain, item_id, vote)`
- `resolve_proposal(domain, item_id, winners)`
- `resolve_proposal_from_votes(domain, item_id)`
- `reject_proposal(domain, item_id)`
- `force_resolve_proposal_from_votes(domain, item_id)`
- `requeue_proposal_for_auto_finalization(domain, item_id)`

This layer is deliberately bounded and narrow, but it is now sufficient to drive governance reward memory from actual proposal outcomes instead of only admin item injection.

### 4. Recent finalized-outcome retention

The newest layer retains recent finalized proposal outcomes in bounded storage:

- Resolved outcome -> epoch + winner count
- Rejected outcome -> epoch + rejection reason
- Bounded expiry buckets delete them later

Discovery reads and sorts only `FinalizedProposalIdsByDomain`, bounded by `MaxRecentFinalizedProposalsPerDomain`; it no longer collects a storage prefix before truncation. A full index rejects resolution transactionally and preserves the active proposal. Admission rejects reuse of a retained finalized identity, preventing an older cleanup touch from deleting a replacement record. Cleanup releases discovery capacity and permits later identity reuse. These extra index reads/writes, encoded capacity and per-entry removal cost require refreshed resource qualification; old generated coefficients do not cover this owner.

`epoch_service.rs::service_finalized_proposal_outcomes` performs one discovery-index `mutate_exists` for each expired identity. For a canonical unique index initially containing m identities, removing n distinct present identities in that call visits m+(m−1)+…+(m−n+1) positions through `retain`, with a fresh logical read/decode and encode/write per mutation. Different domains have separate shrinking sequences. Sharing an original trie key does not eliminate repeated overlay/value processing. These are source-level work operands, not CPU instructions, backend I/O or a conservative Weight. Item IDs and index contents are domain-local; equal index lists in different domains do not merge the pallet's reads/retains. Any content-addressed proof-payload sharing belongs to the host encoding, not this source-work bound.

`ExpiryArrivalReservations` holds one `(epoch, reserved)` pair and is the shared arrival budget for reward-expiry work. `epoch_service.rs::schedule_expiry` charges it inside the same bucket transaction, before the touch is written, so every path that can create an expiry obligation — ordinary resolution, ballot ingress and an `AdminOrigin` forced resolution — draws on one allowance bounded by `MaxExpiringAccountsPerBlock`. Exhaustion returns `ExpiryArrivalBudgetExhausted` and writes nothing, which keeps the caller's authority intact while refusing work the epoch cannot serve. A call naming an epoch older than the recorded one returns `ExpiryArrivalBudgetOutOfOrder` before any write: epochs advance monotonically, so such a call is an invariant violation and must not reset the counter and reopen a partly reserved bucket. `do_try_state` rejects a stored count above the budget. One scalar pair keeps the mechanism bounded by state rather than history.

The budget equals the per-block service capacity, so the ordinary worst case — `MaxMaturingProposalsPerBlock` proposals each resolving `MaxWinningVoteAccountsPerCall` winners in one epoch — consumes it exactly and leaves no recovery headroom. Recovery after a skipped service opportunity therefore needs an arrival-side or service-capacity decision; the pallet itself cannot create the margin.

Specification §6.0 separates pending and terminal-history lifetimes. `FinalizedProposalIdsByDomain` admits bounded per-domain discovery; a global `PendingEnactments` vector and `PendingEnactmentCursor` own rotating service independently of epoch catch-up. Delayed approval commits both reservations atomically with active release. Immediate execution requires discovery capacity but not a pending slot unless the approval remains unattempted. The reference global pending limit is 128, matching the existing domain active capacity numerically without sharing its occupancy; the mock limit of eight exercises rotation under four visits per block. These host bounds select source semantics, not accepted production resource coefficients.

## Core Data Structures

The native discovery capacity regression fills the index through the real finalization owner, then verifies exact-root rollback of public rejection while full, cleanup release and successful retry. It is a capacity fixture, not an elapsed-time enactment replay. A separate public test prevents retained identity reuse and permits it after cleanup. The expiry benchmark now seeds the full bounded index and checks retained cardinality after removing its selected entries; isolated seeded records do not certify complete lifecycle reachability or physical costs. The mock witness benchmark funds its mandatory refundable deposit and minimum balance before measurement.

The extra `service_finalized_proposal_outcomes_diverse(n)` visits n distinct domain indices, with one due entry per domain, and distributes one shared fixture population across them. Its total is selected from `MaxRecentFinalizedProposalsPerDomain` for this fixture, not asserted as a global retained-state bound. Verification preserves all non-due records/index tails and future buckets. This rejected-record profile complements, not replaces, the maximum-record/single-domain repeated-filter fixture. Native conformance does not qualify arbitrary joint populations, trie proof, RefTime or generated coefficients.

### Finite vote-path resource coverage

`funded_maximum_pass_uses_exact_backing_instead_of_normalized_unanimity` funds distinct mock accounts and dispatches 256 signed-origin Pass calls. Each moves one unit into custody. Exact 256/256 enacts once despite normalized 256/512; exact 256/257 retains ordinary maturity despite normalized 256/256. A further voter receives `ProposalVoteSetFull` without a custody position. The supply inputs are independent mock controls, not ledger-derived issuance, signed extrinsics in a block or a host price.

`src/maximum_vote_tests.rs` adds native complete-dispatch witnesses at N=256 for both Binary and Invoice families. Initial primary admission fills the last slot with `7 × u128::MAX`; protection replacement exercises both directions, tail-account search, full target refusal and exact transactional rollback. Initial and replacement Veto cancellation remove the full family-valid ballot value. Resolution rejects a maximum Binary tie and approves the maximum Invoice positive tie with Reduce as winner, crediting all N selected winners. These are prepared frozen snapshots with distinct accounts, not jointly backed signed histories; zero-power protection peers preserve supply normalization and maximum encoded geometry.

`maximum_{invoice,binary}_dispatch_original_witness_survives_root_and_commit` share five complete-dispatch cases: initial primary admission, initial Veto cancellation, tail Pass→Veto cancellation, full-target replacement refusal and late finalized-retention refusal after winner updates/removal. Each uses a committed V1 parent, compares plain/recorded post-roots, retains the original ballot value, authenticates compact decoding against its parent root and rejects a wrong root. Dispatch/root/commit replay uses decoded witness values with original trie-prefix/refcount hints, not an independently serialized proof-only consumer. Refusals restore the exact parent root, ballot, lock and counters; raw witness retention survives commit.

`maximum_family_resolution_populated_history_original_witness_and_late_refusal` adds twelve Binary/Invoice cells: ordinary, forced and supplied-winner resolution, each with success and last-winner retention refusal. History is populated through mock Root dispatch before capture, with three epochs, two account entries, sixteen global entries and 256 winners. The refusal follows preceding winner updates and restores the complete parent root; witness-value replay repeats dispatch/root/commit.

These are conservative frozen-value fixtures, not jointly funded signed histories. Primary companions carry distinct-account `7 × u128::MAX` power; protection peers carry zero power and the mock supplies the caller. These fixtures leave mock protection custody disabled; lock notification is not a production ledger callback. Populated mock history does not establish complete legal joint discovery, rolling windows, cleanup, expiry or host-provider maxima. Original-input and rollback evidence supplies neither independent DB/ProofSize bounds nor physical timing. The separate marked Invoice cases and their host-preparation contract are described under Validation below.

The finite source inventory below separates executable branch evidence from numerical qualification. “Open” means no accepted complete physical bound follows from these fixtures, not that the branch has no behavioral test. DB coverage requires recorder-isolated complete-owner rows; storage-call counts or post-verification counters cannot substitute. No native unit-test duration is a RefTime price.

| Complete path | Native/domain evidence | RefTime | ProofSize | DB | Wasm binding |
| --- | --- | --- | --- | --- | --- |
| Initial primary vote | Both families, last slot, 131-bit frozen power | Open | Both-family original/compact-value replay; maximum open | Open | Open |
| Protection replacement | Both directions/families, full value, tail search | Open | Both-family cancellation replay; other replacements open | Open | Open |
| Replacement refusal | Full target, both directions/families, root unchanged | Open | Both-family original/compact-value replay; maximum open | Open | Open |
| Cancellation retention refusal | Full expiry destination, both families, complete dispatch rollback | Open | Both-family original/compact-value replay; maximum open | Open | Open |
| Immediate Veto cancellation | Initial/replacement, both families, N winner counters | Open | Both-family original/compact-value replay; maximum open | Open | Open |
| Resolution from votes | Full family vectors; populated mock history; ordinary/forced/supplied-winner success/refusal | Open | Both-family original/compact-value replay; joint maximum open | Open | Open |
| Root winner repair | `resolve_proposal(n)` reads full Binary companions and infers tail-selected Nay winners | Open | Binary geometry only | Open | Open |
| Invoice execution | Host executor/settlement and failure tests | Host-owned, open | Host-owned, open | Open | Open |
| Pending execution and failures | Full-topology seeded approvals and exact causes | Open | Original/co-read domain open | Open | Open |
| Historical cleanup | Maximum receipt, independent full indices, hook entry phases | Open | Original/co-read domain open | Open | Open |
| History/tally projections | Wide arithmetic and bounded discovery regressions | Open | Changed value domains open | Open | Open |

Extra `cast_vote_invoice(c)` supplies the five marked Invoice cases under the host Invoice-preparation contract; the separate Binary `cast_vote` is not their universal maximum. Ordinary and forced Binary resolution now retain maximum Nay/Veto/Pass companions and `n` Ayes with 131-bit frozen power; verification requires Approved, exactly `n` winners and Aye inference. This is a fixed-companion/variable-winner source family, not proven monotonic cost or an accepted affine model. The Root repair benchmark independently retains full Binary companions and tail-selected Nay winners.

Complete resolution still needs joint legal winner-memory, expiry/discovery, failure/repair and urgent/confirm domains beyond the populated mock witnesses. Executor success/failure, pending service plus catch-up/cleanup and history projections retain separate host/phase obligations. No WeightInfo method, production coefficient, cap, physical price or artifact binding changes follow from these source/fixture corrections.

The arithmetic envelope is source-derived, not calibrated: with individual primary power below `2^131`, N=256 gives a Binary sum below `2^140` and a family-coherent Invoice sum below `2^141`. Even the five-vector storage envelope is below `2^142`; multiplication by the Perbill denominator stays below `2^172`. `proposal_resolution.rs` sums frozen weights with checked U256 addition and retains floor-rounded approval and lowest-scalar positive ties. These bounds assume the host's declared `7 × u128::MAX` provider envelope; generic hosts must supply their own finite power contract. Custody, protection supply normalization and ratios are unchanged.

Generated annotations must derive `ProposalVotesByItem` bounds from the embedding runtime's current storage metadata, including its key geometry. Neither that metadata nor the encoded ballot value is a complete trie-proof size or physical rate. Refresh annotations and coefficients together only through the standard benchmark metadata/generator route after source/domain and measurement acceptance; hand-editing comments or coefficients does not close that obligation.

### Exact protection: declaration ownership

The reference host has not opted in. The following source coverage does not transfer to exact dispatch Weight; Q-C still needs complete execution rows or a justified dominating bound, including joint proof/DB coverage for the selected host.

| Dispatch owner | Existing evidence | Missing before qualification |
| --- | --- | --- |
| Signed `cast_vote`: exact capture and evaluation | Mock signed Pass with reused custody, capture refusal, unavailable versus zero supply and funded 256-Pass exact decisions against contradictory normalized signals; host `exact_protection_backing` protocol/VETO scope with zero and `u128::MAX` conversion; signed replacement in both directions, second-proposal custody reuse, late lock/unlock rollback, exact capture refusal after incremental transfer, committed unanimous Pass with unavailable supply and re-evaluation on replacement, and isolated exact 256-voter fold on terminal refusal and retry | Default-policy activation and complete Q-C execution/proof evidence; isolated host tests are not activation |
| Signed `cast_vote`: immediate Veto | Both-family pallet cancellation fixtures, failed immediate-veto rollback and exact-policy mock cancellation with unavailable supply; signed-origin terminal refusal and next-epoch recovery with no prior ballot or a funded exact Pass; immediate cancellation skips exact supply even on rollback | Enabled-host late-refusal geometry and complete Q-C execution/proof evidence |
| Signed `cast_vote` for urgent and immediate upgrade | Extra `cast_vote_urgent_upgrade(c)` checks both maturity destinations. `cast_vote_urgent_expiry(c)` adds expiry success and refusal at one voter and at capacity, full Binary companions and full Pass refusal. `cast_vote_urgent_replacement(i,c)` adds Veto removal at source index i with an incremental lock. | Qualified exact-host execution and proof across source positions, target occupancy and joint storage domains |
| Root `requeue_proposal_for_auto_finalization` | Regular last-slot move, extra `requeue_full_window_refusal`, indexed-source and absent-source fallback controls; native diagnostic rows (840/831 B, unqualified) | One qualified Q-C artifact comparison of forward probes, source removal/preservation, fallback/same-source read shapes and preserved refusal on both RefTime/ProofSize/DB; requeue reads only active record/reservation/maturity buckets and never evaluates ballots |

`WeightInfo::cast_vote()` is shared. The regular Binary benchmark fills the last expiry slot on immediate Veto, not Pass. Invoice `c=3` rejects a full vote target and `c=4` reaches expiry refusal on Veto replacement, not urgent resolution. In `cast_vote_urgent_upgrade`, `c` selects maturity occupancy only. `cast_vote_urgent_expiry` separately isolates terminal admission. In `proposal_resolution.rs`, urgent authorization and active removal precede recording approval as `NotAttempted`. `proposal_execution.rs::maybe_execute_proposal_payload` admits terminal cleanup **before** checking the preimage or invoking the executor. A full expiry bucket therefore rolls back earlier writes but does not execute an upgrade and then undo it. Neither committed writes nor the successful payload path alone bound the cost of refusal.

`funded_exact_replacement_preserves_order_and_custody_at_every_veto_index` starts with 512 mock voters, one eligible unit each and a separate account survival balance. Each Veto voter replaces into the last Pass slot and back under signed dispatch. Descending source indices leave the next voter in place. One run reuses custody. The other funds one additional unit per account and raises both supply providers to 1,024. The test checks each transfer delta, the complete frozen ballot order and power, exact Pass backing, unchanged peer custody and single participation. Veto never exceeds half the supply and Pass cannot reach unanimity.

An unfunded increment fails the Balances keep-alive check. With funding, unavailable exact capture rolls back the transfer. Each refusal preserves the storage root. Once Pass is full, the test checks rejection from all 256 source indices with an unchanged root across each sweep, including a further funded increment available to every voter. These mock controls leave joint execution with primary companions, terminal work and qualified host pricing open.

`malformed_prior_pass_reports_exact_evaluation_failure_without_rejecting_new_custody` replaces only the first stored snapshot with `None` or `U256::MAX`. A second funded one-unit Pass commits and reports `Backing` or `TallyOverflow` respectively, preserving ordinary maturity despite normalized unanimity. Replacing the first ballot through Veto and back to Pass restores authorization without another debit. These are injected evaluation inputs, not histories produced by the mock capture provider. An unavailable new capture instead rejects the vote. Other hosts must establish their own backing bounds; neither these cases nor native timings qualify generated RefTime, ProofSize or DB terms.

### Winning-vote window

`WinningVoteWindow` stores:

- `last_epoch`
- Fixed-width bounded epoch slots
- `rolling_sum`

Each epoch slot holds bounded `item_id`s.
The implementation constructs the exact configured slot width without fallible pushes, rotates the ring forward on access, and clears expired slots as epochs move. Stored windows must retain exactly `WinningVoteLookbackEpochs` slots: mutation returns `RewardWindowInvariant` on disagreement, read projections return zero reward power, and expiry service leaves malformed state untouched rather than panicking. Rolling, participation, winning, authored, and successful-authorship increments are checked and return `RewardCounterOverflow`; transactional proposal and resolution ingress restores prior windows, counters, custody, and proposal state on a late counter failure. Runtime integrity requires the configured maximum rolling count and retained finalized-outcome capacity to fit their stored widths.

### Participation counters, proposal tally, and status surfaces

`ProposalBallot` stores two `U256` fields, so its SCALE width is `AccountId + Epoch + 64`. `ProtectionBallot` stores two normalized `u64` fields and an `Option<U256>`: width `AccountId + Epoch + 17` absent, or `AccountId + Epoch + 49` present. The encoded type bound accounts for five primary and two maximum-width protection vectors with their separate compact lengths. Binary admits two primary directions and Invoice admits four. These family geometries do not prove jointly funded public history. Replacement still rewrites the monolithic value; finalization removes it.

`ProposalVoteTally` is 316 bytes; `FinalizedProposalOutcome` can retain a `U256` veto weight, so its maximum variant need not be Approved. Codec and storage-metadata bounds are not trie witnesses or RefTime qualification; numerical owners require independent proof, branch/domain coverage and calibrated execution evidence.

The `cast_vote` benchmark selects the protection helper's Binary domain and requires overlapping primary/protection windows. Before the measured Veto it asserts Aye/Nay/Pass lengths N, Veto N−1, empty Invoice-only directions, distinct accounts, exact encoded payload size and no prior immediate cancellation. Seeded ballots use the configured providers, including zero-power unfunded protection peers; they do not establish signed admission/custody history. At N=256 with 100-byte primary and 53-byte normalized protection ballots the pre-call value is 78,294 bytes (four two-byte compact lengths plus three empty prefixes). The generated `bench_cast_vote` test requires terminal `VetoCancelled` and ballot removal. This repairs the selected Binary fixture only: Invoice, replacement, other resolution branches, complete physical cost and existing generated coefficients/Wasm remain unqualified by it.

Public read helpers now expose these governance-observability layers, and the same bounded set is exported through FRAME view functions for direct client/light-client consumption without forcing browser-side reconstruction:

1. `govxp_counters(domain, account)`
   - Rolling winning participation inside the bounded live tail
   - Cumulative total participation
   - Cumulative total winning-side participation
   - Cumulative total authored proposals
   - Cumulative total successful authored proposals
2. `recent_finalized_proposals(domain)`
   - Bounded per-domain recent-finalized proposal discovery
   - Newest-first records carrying explicit `ProposalIdentity { domain, item_id }` plus one canonical `FinalizedProposalRecord`
3. `proposal_vote_tally(domain, item_id)`
   - Voter counts
   - Weighted primary-track `Aye / Nay / Amplify / Approve / Reduce`
   - Weighted protection-track `Veto / Pass`
   - Total primary turnout plus total protection turnout
4. `proposal_vote_power_profile(domain, item_id, vote_kind)`
   - Runtime-declared power-profile identity for the live track family behind that vote kind
   - Current runtime returns `DecliningDirectStake` for ordinary `Aye / Nay`
   - Current runtime returns `DecliningVetoAsset` for protocol / network protection-track `Veto / Pass`
   - Current runtime returns `DecliningNativeStake` for `$BLDR`-domain protection-track `Veto / Pass`, backed by locked `$NTVE`, locked `stNTVE`, and locked `$NTVE/stNTVE` LP-derived `NativeVotePower`
5. `proposal_resolution_state(domain, item_id)`
   - `VotingWindowOpen { current_epoch, maturity_epoch }`
   - `PassingAye`
   - `PassingAmplify / PassingApprove / PassingReduce` when family policy enables invoice-style primary resolution
   - `PassingNay`
   - `Rejected { reason }`
6. `proposal_status(domain, item_id)`
   - `Active(ProposalResolutionState)` while proposal storage still exists
   - `PendingEnactment { approval: ProposalApproval { approved_epoch, winner_count }, enactment_epoch }` after successful finalization when a positive enactment delay is scheduled and not yet elapsed; the shape cannot nest a rejected or already executed outcome
   - `Finalized(FinalizedProposalOutcome)` once proposal state is gone and either no enactment delay exists or the pending window has elapsed; approved outcomes reuse one `ProposalApproval` and one typed enactment result
7. `proposal_metadata(domain, item_id)`
   - Additive proposal-meaning scaffold over one item
   - `CadenceMode + ProposalPayloadKind + payload_hash`
   - Proposal submission now requires explicit cadence mode, payload kind, and payload hash at the extrinsic boundary; tests/helpers that want a shorthand must provide their own local wrapper above that contract
8. `proposal_execution_authority(domain, item_id)`
   - Additive execution-scope scaffold derived from payload kind
   - Currently resolves to one of `Root`, `DomainTreasury`, `DomainParameters`, or `NonExecutable`
9. `authorized_runtime_upgrade()`
   - Additive bounded runtime-upgrade authorization scaffold over the current chain state
   - Reports whether governance (via the system pallet) has already authorized one runtime code hash for later relay/application and whether the later apply step still requires version checking
   - The current operator/tooling line interprets that bounded view through three truthful phases: `awaiting-governance-authorization`, `authorized-hash-mismatch`, and `ready-to-relay-code`
10. `proposal_admission_policy_view(domain, payload_kind)`
- Canonical bounded classifier projection over one `(domain, payload_kind)` pair
- Reports authority, `General | Strategic` capacity lane, domain lane limit, per-author limit, signed-preimage requirement, and opening fee from the same policy consumed by dispatch
- Protocol / Native `L1RootAction`, `L2ParameterChange` and `Intent` are `PrimaryEligibleSigned`; non-protocol `Intent` plus tactical `$BLDR` `L2SignalToL1` and `L2TreasurySpend` are `Signed`; remaining combinations are `AdminOnly`
- Opening fees apply only to signed combinations and provide economic friction without replacing structural domain, reserve, author, bucket, ballot, or service bounds
11. `proposal_payload_availability(domain, item_id)`
- Additive payload-readiness scaffold over one item
- Reports whether the stored `payload_hash` currently has a registered preimage and whether that preimage is requested in the canonical runtime preimage subsystem
12. `payload_hash_preimage_status(payload_hash)`
- Additive preimage-status scaffold over one payload hash before proposal submission exists
- Reports whether that exact hash already has a noted preimage, whether it is requested but not yet noted, and the noted payload length when available, so browser-side advisory composition can stay on canonical governance query surfaces instead of reading raw preimage storage layout directly
13. `payload_preimage_note_cost(payload_len)`
- Additive bounded preimage-note cost scaffold over one byte length
- Reports the current runtime's generic preimage note deposit for that payload length so browser-side signed advisory composition can quote the optional `Preimage.note_preimage` path honestly without hardcoding runtime pricing constants
14. `payload_admission_witness(payload_hash, (domain, payload_kind))`
- Reports the compact typed evidence produced from the exact noted bytes by the bounded host validator
- Binds encoded length, semantic domain/kind, derived execution authority, schema version, and runtime-spec compatibility without exposing or rereading the payload bytes
15. `proposal_primary_track_family(domain, item_id)`
- Additive primary-track contract scaffold over one proposal item
- Reports whether the current runtime treats that proposal's primary lane as `Binary` or `Invoice`
- The current reference runtime now returns `Invoice` for tactical `L2TreasurySpend` in the canonical `$BLDR` domain and `Binary` elsewhere on the current launch line

`proposal_primary_track_tally(domain, item_id)` is the companion family-aware primary-lane summary.
For binary families it reports `Aye / Nay` weights plus the current leading side.
For invoice families it reports `Amplify / Approve / Reduce / Nay` weights, aggregate positive weight, and deterministic lowest-scalar tie-breaking for the current leading positive option.

`retained_proposal_winning_primary_option(domain, item_id)` is the retained finalized-outcome companion.
It reports the already-selected winning primary option (`Aye / Nay / Amplify / Approve / Reduce`) while bounded finalized retention still exists, so delayed enactment, clients, and audits do not need to reconstruct winner identity from internal executor paths or raw tallies alone.

15. `proposal_timing(domain, item_id)`
- Additive timing scaffold over one active proposal
- Submitted epoch, protection open/close, ordinary primary open/close
- Optional urgent-open override and optional pending-enactment epoch
16. `proposal_urgent_eligibility(domain, item_id)`
- Additive urgent-policy scaffold over one proposal item
- Reports whether that proposal's current `(domain, payload_kind)` combination is configured as expeditable by the runtime policy surface
- Eligibility is supplied by the host's selected `ProposalUrgentPolicyProvider`; the package does not impose an all-false default on a nonunit binding

That last distinction is important: a matured proposal may already be logically failing policy and still be `Active(Rejected { ... })` until explicit/manual/automatic finalization executes.

Active proposer identity is also chain-native today through the bounded `ProposalAuthorsByItem` storage getter, even though the current implementation has not promoted that tiny active-only surface into a dedicated view helper yet.

## Storage Topology

- `WinningVoteWindows[(domain, account)]`: per-account rolling winning-memory tail; sparse, zero-sum evicted
- `ParticipationTotalsByAccount[(domain, account)]`: cumulative participation totals
- `ProposalAuthorshipTotalsByAccount[(domain, account)]`: cumulative authorship totals
- `WinningVoteResolutionWindows[domain]`: resolution-once memory; prevents duplicate live-horizon ingestion
- `ActiveProposals[(domain, item_id)]`: live proposal registry storing `submitted_epoch`
- `ProposalAuthorsByItem[(domain, item_id)]`: explicit logical proposer / sponsor per active proposal
- `ProposalMetadataByItem[(domain, item_id)]`: `CadenceMode`, payload kind, and payload hash scaffold
- `PayloadAdmissionWitnesses[(payload_hash, (domain, payload_kind))]`: compact typed evidence used by signed admission; physical identity permits one hash to be validated independently for distinct semantic domain/kind pairs without overwriting another pair
- `ProposalVotesByItem[(domain, item_id)]`: bounded primary/protection ballot sets with frozen weight/raw power
- `GovernanceLocks[account]`: aggregate `lock_until` extended to the maximum touched enactment horizon
- `VotePowerCustodyByAccount[(account, lock_id)]`: one aggregate transferable source position containing its locked amount and maximum ballot horizon
- `ProposalUrgentAuthorizedAt[(domain, item_id)]`: authorization epoch for either urgency policy; neither a unit tag nor a retained authorization receipt
- `ProposalPendingEnactmentAt[(domain, item_id)]`: original due epoch until a terminal result commits, including immediate work whose executor is unavailable
- `PendingEnactments` and `PendingEnactmentCursor`: globally bounded membership and rotating per-block visits; no epoch-copy retry topology
- `FinalizedProposalIdsByDomain[domain]`: bounded discovery authority for pending approvals and retained terminal records
- `ActiveProposalIdsByDomain[domain]`: bounded canonical active enumeration, domain-local cap/cardinality owner, and terminal-membership corruption boundary
- `ActiveProposalIdsByDomain[domain]`: canonical bounded live list for active item ids in one domain; the same cleanup removes the id and author once before resolution, rejection, or veto cancellation commits
- `ProposalMaturityBuckets[epoch]`: epoch-keyed auto-finalization schedule, no global active scan
- `FinalizedProposals[(domain, item_id)]`: queryable temporary `FinalizedProposalRecord` owning the lifecycle outcome and optional typed execution success/failure detail together
- `ProposalWinningPrimaryOptionByItem[(domain, item_id)]`: retained resolved primary-side winner for enactment
- `FinalizedProposalOutcomeExpiryBuckets[epoch]`: finalized-outcome retention control
- `ExpiryBuckets[epoch]`: winning-vote expiry schedule for accounts whose memory may decay
- `LastProcessedEpoch`: `on_initialize` service cursor preventing repeated work

Epoch values are admitted through exact `Epoch <-> u32` round trips; voting-window rotation rejects unrepresentable epochs and uses saturation only for the explicit pre-genesis expiry floor. Proposal, confirmation, enactment, retention, and reward-expiry deadlines use checked addition. Unrepresentable horizons return `EpochArithmeticOverflow`; terminal rescheduling does not clamp to `u32::MAX` or fabricate a later epoch.

With `MaxEpochCatchUpPerBlock = 1`, empty epochs advance chronologically, while `CurrentEpochServicePhase` serializes maturity, finalized-outcome expiry and reward expiry for the first owned epoch. Each nonempty phase processes its configured cap and preserves the suffix under that epoch key. `on_initialize` additionally visits bounded pending members using the actual current epoch before historical catch-up. An unavailable executor advances rotation without changing the due epoch or retaining the chronological cursor. The removed pending epoch phase has no compatibility alias. The combined hook, changed storage proofs and per-attempt owners require new physical qualification; previous generated phase/item coefficients do not certify this composition.

A one-epoch catch-up limit does not recover cursor lag when the host epoch also advances once per invocation: a multi-call bucket leaves lasting lag even after subsequent buckets are empty. Sparse hook invocation increases that lag. `src/epoch_service.rs::service_current_epoch` owns this chronological behavior; `src/tests.rs::epoch_service_advancing_clock_profiles_expiry_bursts_and_catch_up_debt` witnesses empty, at-cap, over-cap and sparse-invocation cases with real winning-vote ingress. Frozen-clock convergence is not an advancing-clock latency guarantee. The native fixture establishes service behavior, not workload frequency or production Weight.

`src/tests.rs::epoch_service_bounded_windows_separate_burst_recovery_from_sustained_overload` exercises the same service implementation under test-only invocation windows and configurable mock scan limits. Empty-epoch catch-up headroom can restore the cursor after a finite burst, but cannot compensate for sustained arrivals above the bounded account-service rate. A temporary cursor catch-up does not establish queue stability. The fixture models service opportunities only; it does not implement exclusive block modes, execute mandatory network operations or certify the extra reads introduced by a larger scan limit.

Pending approvals publish no history-expiry touch. `admit_terminal_cleanup` reserves the actual terminal epoch plus nonzero retention before any effect, and `maybe_execute_proposal_payload` binds the existing approval and transactionally commits the result, pending release and cleanup. A nested effect transaction rolls back executor-reported partial failure before recording the typed failure. Cleanup-capacity refusal rolls back the complete attempt, leaves the original pending obligation intact and invokes no effect. Due time alone never changes Pending status into a terminal result.

**Pending ownership at execution.** In canonical histories, `epoch_service.rs::classify_proposal_admission` excludes retained identities. Both resolution paths remove active state and `record_finalized_proposal_outcome` rejects a pre-existing record before inserting the provisional approval. A live pending member requires a matching due pointer and an unattempted finalized approval (`reward_memory.rs::do_try_state`). Thus the newly approved item cannot already own a slot. The converse holds at committed boundaries, not between provisional insertion and execution. This argument assumes the admitted writers and no host re-entry or direct mutation of lifecycle storage.

| Caller of `maybe_execute_proposal_payload` | Membership at entry | Consequence |
| --- | --- | --- |
| `resolve_enactment_or_execute` on immediate Pass | Never admitted | A terminal result has no member to remove. Cleanup refusal rolls back the vote, not a queued attempt |
| Ordinary zero-delay resolution | Never admitted | Scheduling already calls release before execution; a terminal result calls it again |
| `service_pending_enactments` for delayed or retried work | Existing due member | Terminal publication must release pointer and member and repair rotation. Refusal preserves the original obligation; service may advance the cursor |

An unavailable executor returns without a terminal result. Fresh resolution then admits the still-unattempted item at the current epoch or rolls back if full; pending service keeps its original due epoch. A committed missing-preimage or executor failure is terminal, not a retry. The same release helper runs for these outcomes, advisory completion and success. Rejection and veto clear the pointer during active removal. Terminal history expiry therefore has no remaining pending obligation.

Only the fresh caller proves the membership search unnecessary for logical release. Neither urgency, zero delay, due time nor `NotAttempted` alone proves that distinction on a later visit. The current `ValueQuery` mutation can store an empty vector on a miss, so omitting it is not generally state-root equivalent. The expiry worker’s omission of an absent-pointer delete has no such value change.

`terminal_results_release_pending_authority_before_history_cleanup` covers ten immediate/delayed mock histories: both advisory kinds, missing preimage, executor failure and success. It checks absent pending authority while terminal records/metadata/index/expiry are still retained, then services actual cleanup. Rejection/veto tests assert the same absence. `late_bookkeeping_refusal_restores_pending_authority_and_all_effects` removes the finalized record inside the test executor after writing its effect; the ensuing refusal restores the complete storage root and original due authority despite one observed invocation. Next-block recovery invokes once more and commits terminal release at the new epoch. The fault switch is test-only, thread-local and reset per externalities fixture; it adds no consensus diagnostic state.

`remove_active_proposal_storage` also clears `ProposalUrgentAuthorizedAt` whenever ordinary finalization ends active residence, including approval before delayed execution. Metadata survives; winning-option storage is retained or removed according to the resolution path. Expiry still removes both auxiliary keys, so its removals are not uniformly present-key operations. This source distinction neither makes absent removals free nor qualifies arbitrary host mutation, reentrancy or a further elision.

Mock admin ingress here witnesses package lifecycle, not reference signed-ingress acceptance. These witnesses do not assert that arbitrary corrupt storage is reachable, qualify other host callbacks or supply physical Weight. Expiry does not repair malformed pending state or earn a numerical fee or reserve credit.

Native tests also cover delay longer than retention, repeated unavailable service and later recovery, full retention after a late effect, full cleanup destination refusal before effects, and rollback of an executor-written storage marker on failure. Six real submitted/resolved mock items exercise rotation with unavailable executable members and independently completing advisory members; these tests preserve bounded ordinary epoch service. Try-state reconciles discovery, pending pointers/membership/cursor and exact terminal cleanup deadlines. They establish semantics, not host-specific numerical bounds.

The pending-service benchmark uses a separate host helper for executable payload preparation; maximum admission-witness preparation remains independent. Ordinary approval epoch one now selects service/due as one plus configured `ProposalEnactmentDelay`, using checked epoch arithmetic and rejecting unrepresentable block context rather than saturating it. Setup rejects advisory kinds, unavailable executors and absent preimages. After service, verification requires the original approval, actual `Enacted` epoch, a success detail and released pending authority for every admitted item, so advisory completion or recorded execution failure cannot substitute for execution. The native mock benchmark exercises the executor transaction.

Seeded approvals establish benchmark authority, not a public proposal history. Distinct-preimage/effect/failure profiles, global pending capacity, maximum discovery and cleanup, nested transactions and simultaneous pending plus historical servicing still need complete cost owners and applicable generated bindings. The executor interface currently returns no inner Weight. The [reference integration](../../../../docs/deos/actors.integration.en.md#governance-activation-flows) owns its concrete L2 payload and qualification.

Extra `service_pending_enactments_full_topology` fills the configured global pending set and starts at its due tail, leaving earlier peers not yet due. Its default service epoch remains one plus delay, preserving due approval one/future approval two. Shared `prepare_full_pending_enactment_topology` separates setup and the complete verification closure from the unchanged service body. It distinguishes service epoch E from preparation epoch P: due approval is E−delay and future approval is one later; both must be positive/already published by P. Existing benchmark and same-epoch native entrypoints retain P=E. A zero-delay host with nonempty future peers skips before host preparation; zero delay remains supported by the simple profile.

Its categorical selector chooses terminal cleanup with exactly one slot per configured visit available, or a completely full destination. Setup publishes metadata, discovery, records and pending authority through their owners. Success verifies retained peers, each enacted receipt, pending release and a full cleanup bucket. Refusal preserves the complete root after restoring only the expected rotating cursor; a prior no-op FRAME transaction normalizes level metadata, and verification uses a raw overlay layer so its own FRAME level cannot contaminate comparison.

The native-only `verify_pending_enactment_benchmark` bridge selects the existing simple or full-topology fixture and uses SDK `test_instance`/`TestRecording`: a caller observer reads prepared state immediately before service without collecting timing or ProofSize. Native regressions check exact ordinary due identity in all three reference cases and zero-delay rejection plus both positive-delay mock outcomes. Full-topology verification preserves every future peer's result, metadata and due pointer, as well as the existing pending/cleanup and exact refusal-root assertions.

Native `std + runtime-benchmarks` callers can use `prepare_full_pending_enactment_hook(epoch, cleanup_refusal, payload_source)` without dispatching the pending pass. `None` retains the default helper. `Some((domain, kind, hash, winning_option))` binds already-noted executable source data without invoking it; unsupported kinds or missing preimages skip before Governance seeding. An optional primary winner is stored for every pending member. This prepares source semantics, not timing, a proof recorder or public proposal authority.

Native `prepare_full_pending_enactment_parent(child_epoch, payload_source)` selects P=E−1 and no dense-destination refusal. It prepares the predecessor block number, terminal peers dated P in P+retention, and an initially empty E+retention destination; approval dates later than P reject before host preparation. Zero child epoch, unrepresentable context and unsupported full-future cohorts skip without changing protocol support. This is a Governance date-aligned stage, not public history, a complete System/header parent or a bound on producer rates. The host still owns its epoch/block relation and complete caller. Retained peer-bucket assertions cannot be silently discarded if an outer phase expires that bucket.

The one-shot verifier takes an explicit slice of `(due_item_id, failure_reason)` expectations. An empty slice retains the original all-success requirement and is hardcoded by the benchmark. Entries must be unique due IDs; only their exact reasons and `ExecutionFailed` outcomes are accepted, while every unlisted due item must succeed. Peer/result/metadata/due/winning-option and cleanup assertions remain, and the refusal profile accepts no expected failures. Its exact-root check after cursor normalization is unchanged; unrelated historical mutations need a caller-owned root composition. `pending_failure_expectations_preserve_default_success_and_exact_causes` rejects unexpected failure and wrong cause, and accepts the exact expected causes.

This is a configured topology witness with seeded approvals and shared executable preimage, not a public construction history or complete numerical maximum. Hosts unable to construct its joint bounds explicitly skip the diagnostic. It remains excluded from production regression, and the script requires exact `--extra --raw-only --json-file` selection. Discovery admission happens during setup; complete discovery/phase and host-effect resource owners remain separate.

The `service_finalized_proposal_outcomes` benchmark asks the cfg-only host `BenchmarkHelper::prepare_maximum_finalized_execution` for domain, payload identity and a reachable success-detail template. Setup requires exact `MaxEncodedLen` for the success detail, and for the completed record plus the structural difference between its actual outcome and the maximum outcome enum variant. A wider `VetoCancelled` variant does not make an Approved record with a success receipt equally large or make that mixed maximum reachable. An unavailable or smaller detail fails closed. Setup retains payload metadata and the winning primary option. These are terminal historical fixtures, not pending execution authorization; theoretical record bounds remain separate from recorded fixture bytes.

Approval precedes each Enacted epoch by the configured ordinary enactment delay. The first terminal epoch plus unchanged retention selects cleanup time; `n` due records expire there, and maximum-sized peers occupy bounded future buckets with terminal epochs no later than service. Unsupported joint service, discovery or retention limits explicitly skip this profile. The native fixture regression checks the maximum-sized Invoice detail and exact removal/preservation of record, metadata, winning option, index, future expiry and pending state. Empty pending state in this fixture is not nonempty pending-topology coverage.

Verification requires exact retained identity order, result and metadata equality, unchanged future expiry buckets and pending membership/cursor, removal of the due results/metadata and release of the consumed expiry key. It covers maximum encoded completed-record geometry in a full single-domain retained index, not optional resolution companions, independent full domain indexes, multi-epoch catch-up or the combined hook. Preparation and verification remain outside the measured cleanup call; the reference integration owns raw observations and artifact identity. Production numerical binding remains open.

Extra `on_initialize_finalized_cleanup(n,p)` brackets the actual `Hooks::on_initialize`, including epoch-provider evaluations, empty pending service, catch-up discovery, cleanup and phase/cursor control. It shares `prepare_finalized_cleanup` and the complete preservation verifier with the helper benchmark; the retained helper's marked body is unchanged. `p=0/1` selects initial Maturing/FinalizedOutcome; these are categorical entries, not a fitted continuum. The profile requires the prepared block to produce the expected host epoch or skips, and finishes in RewardExpiry with the completed cursor still E−1. It covers one full single-domain index/maximum records and empty pending only, not distinct full indices, pending effects, catch-up history or a numerical upper. Native `verify_complete_finalized_cleanup_benchmark(n,phase)` uses SDK unit recording without physical sampling. It has no WeightInfo port or production binding.

Extra `on_initialize_full_index_value_classes(q)` uses the same private strict constructor, selecting one/two original value hashes via q0/q1. Setup clears the SDK whitelist; the marked body remains only the actual initialization hook and the original preservation checker runs afterward. There is no WeightInfo port. Native `verify_full_index_value_classes_benchmark(q,recording)` exposes its generated v2 boundary to caller-owned recording, not a second runner. Clock-free native recording verifies baseline0, original payload membership and stop-before-verification; metadata lists the selector only with extras. Its [source/schema canary contract](../../../../docs/deos/actors-performance-assurance.specification.en.md#value-class-emitted-sourceschema-canary) permits only two excluded emitted checks, not rate calibration or production dominance.

Those proof-coordinate checks pass for their pinned snapshot, where terminal verifier calls polluted returned DB counts after body-proof capture. Current `service_finalized_proposal_outcomes`, its diverse helper and this full-index extra use `check_*()?; Ok(())`: only Ok is the unconditional Result tail; strict checks reside inside v2's verify branch. Three generated-instance regressions inject index corruption after stop, requiring success at verify=false and refusal at true, including both q cases. Marked bodies are unchanged. The old emitted DB rows remain historical/polluted; no corrected emitted footprint or production price is qualified.

The runtime's opt-in `full_index_value_classes_sdk_return_separates_optional_verification` now exercises ordinary `Benchmarking::run_benchmark`, not a custom stop callback. On the same distinct-value source it checks clean returned counters at false, verifier-inclusive counters at true and equal saved end proof. SDK commit/returned-row ownership is therefore qualified for that native point; timing fields are ignored. This does not refresh old emitted rows or supply physical rates, complete root/host coverage or production weights.

Extra `on_initialize_finalized_cleanup_diverse(n,p)` brackets the same actual hook with n distinct due-domain indices and categorical p0/1. Shared `prepare_diverse_finalized_cleanup` supplies the existing helper and this caller with identical rejected-record/shared-population setup and peer/future/pending preservation. The helper's marked body remains unchanged. Both hook entries require matching host epoch and empty pending/maturity, finish in RewardExpiry and retain cursor E−1. Native `verify_complete_diverse_finalized_cleanup_benchmark` checks the generated SDK body without physical sampling. This complements the maximum-record/single-index source; it does not multiply per-domain maxima, establish public history or cover pending effects, all failure branches, physical bounds or a production Weight port.

`prepare_independent_full_indices_cleanup_hook` prepares two complete domain indices rather than sharing one capacity between domains. Every identity/terminal touch is inserted through the lifecycle owner; equal ordered ID lists have separate complete record sets. Terminal dates respect the shared bucket cap, and the current clock is at least the latest terminal and selected old expiry. The seeded completed cursor is old expiry−1, not the current clock. Its strict verifier preserves all peers/later buckets/pending authority and requires RewardExpiry with unchanged old cursor after the actual hook. This benchmark-only preparation creates an internally reconciled state, not public history or proved service-debt attainment. Native tests reconcile try-state; there is no sampling selector, Weight port or physical bound.

`prepare_independent_full_indices_cleanup_component` reuses that constructor but returns cleanup-only verification for composition. Prepare it before pending setup, then use the pending topology's independent verifier for membership/receipts and effects. Raising the current clock does not move the old cursor-selected cleanup epoch. The whole-hook wrapper adds its original pending-neutral checks around the shared cleanup verifier; a cursor-mutation regression protects that boundary. A joint success source covers the actual two-owner hook. Pending-only refusal root guards remain scoped to their original complete-state domain and are not implicitly composable with committed cleanup.

`prepare_independent_full_indices_value_contrast(distinct_values)` preserves the strict whole-hook checker and optionally increments only the second domain's final peer identity. Its finalized record and expiry touch are created together through the same lifecycle owner. Index lengths, due cohort, phase and logical filtering stay matched; equal values require one original hash and distinct values two. Peer verification follows actual prepared indices rather than assuming equal ID lists. Existing whole-hook/component entrypoints select the original shared-value case; no consensus policy or Weight port changes.

With both `std` and `runtime-benchmarks`, `Pallet::verify_maximum_finalized_cleanup_benchmark(recording)` invokes the existing generated fixture through SDK `BenchmarkingSetup::instance` with verification enabled. It selects the unchanged host maximum, refuses unsupported component bounds and accepts the standard SDK `Recording` boundary adapter. The reference counter-only recorder commits/reset-tracks before the body and captures actual SDK counters/prefix rows after its commit but before verification; it requests neither timing nor ProofSize. The bridge adds no storage, extrinsic or runtime API and is absent from ordinary/no-std builds. Maximum-record, retained winning-option and exact due/future-state assertions remain enabled. Counters establish the selected fixture footprint, not public history, physical I/O or complete hook qualification.

Native `signed_l2_actor_admission_enacts_after_real_ordinary_delay_on_declared_presets` now passes on both named presets: signed Stake, noted preimage, witness, proposal, Aye and post-enactment User creation use Executive extrinsics. Governance hooks run from epoch 1 through ordinary maturity, the unchanged 43,200-epoch delay and terminal retention. No Root resolution, direct executor, pending-record injection, cursor reset or genesis override substitutes for admission. The test requires the production vote-power provider and is excluded from benchmark builds that replace power with one.

Native `signed_l2_breaker_freeze_and_thaw_enact_on_declared_presets_without_root_recovery` additionally passes on both presets. Signed ordinary proposals set and clear the existing breaker without Root recovery, including thaw submission while it is set. User admission stays disabled, System identity is preserved and fees still reach Fee Sink. Historical service may delay maturity: the fixture retains the real cursor and derives the unchanged 43,200-epoch delay from actual approval. This certifies the existing partial breaker, not the normative full machine freeze.

This is native signed-dispatch and Governance-hook conformance. The fixture supplies the existing minimal Actor prepass context; it does not author/finalize all intervening parachain blocks or prove consensus inherents, exact-Wasm identity or physical maxima. Full machine-freeze conformance and complete resource/ABI/artifact bindings remain open. The declared hook-envelope diagnostic now adds pending service to every historical branch; fitting stale declared coefficients is not refreshed physical qualification.

`signed_l2_breaker_thaw_imports_complete_blocks_on_declared_presets` continues the same preparation with four linked complete blocks per preset around actual thaw due. The runtime's Full Executive harness authors consensus inherents, signed transfers and all hooks, then imports each block against its exact prepared pre-state and checks roots. Frozen Fee Sink state/Deadline survive; due service commits the approved setter receipt, and cadence resumes with User admission disabled and System identity preserved. Before the suffix, the minimal prefix's Timestamp owner is finalized through its hook. The parent header is constructed from prepared state; the prefix is not a complete chain. Exact Wasm, maximum pending/effect geometry and resource bindings remain open.

`Migration state`:
The current fresh-genesis storage baseline is `4`. In addition to the active ballot and account-lock topology, `PayloadAdmissionWitnesses` stores compact typed admission evidence under payload hash plus domain/kind identity; this repository ships no bridge from baseline `3`, and a downstream live lineage must own an explicit bounded migration before adopting this layout.

## Core Execution Flows

### 1. Winning-vote ingestion

Low-level ingress surfaces:

- `record_winning_vote(domain, item_id, account)`
- `record_winning_vote_batch(domain, item_id, accounts)`
- `ingest_winning_vote_resolution(domain, item_id, account)`
- `ingest_winning_vote_resolution_batch(domain, item_id, accounts)`

Implementation behavior:

1. ensure lookback > 0
2. load current epoch
3. record the item once in the domain-level resolution window
4. increment cumulative winning participation, and when the helper is the only available participation ingress also increment cumulative total participation for the provided accounts
5. record the item for each account in the account-level winning window
6. schedule account expiry at `current_epoch + lookback`
7. emit `WinningVoteRecorded`

The batch helpers are transactional, so late failures do not strand partial reward memory.

### 2. Governance participation coefficient calculation

`governance_participation_coefficient(domain, account)`:

- Reads the account's winning-vote window
- Rotates it to the current epoch
- Returns `rolling_sum / (lookback * max_votes_per_epoch)` as `FixedU128`
- Returns zero if the window is absent or empty

So the coefficient is normalized against the runtime's own configured capacity, not against an unbounded historical total.

### 3. Proposal submission and voting

`submit_proposal(domain, item_id, proposer, cadence_mode, payload_kind, payload_hash)`:

- Admin-only explicit submit path
- Reuses the single admission classifier in admin mode, including duplicate, capacity-lane, author-index integrity, and per-author bounds
- Checks duplicate active proposal for the same item
- Derives the capacity lane from the existing `(domain, payload_kind)` submission-authority binding
- General proposals stop at `MaxActiveProposalsPerDomain - StrategicProposalReserve`; protocol `L1RootAction` may consume the complete domain cap
- Uses the existing domain count and active-id list; no strategic count, second collection, or caller-selected priority exists
- Scans the bounded active-id list and canonical author records to enforce `MaxActiveProposalsPerAuthor` per domain without another count cache
- Fails closed when an indexed active proposal lacks its canonical author record
- Records `submitted_epoch`
- Records one explicit logical `proposer` / sponsor for that active item
- Records additive proposal metadata (`CadenceMode + ProposalPayloadKind + payload_hash`)
- Increments the proposer's cumulative authored-proposal GovXP counter
- Computes `maturity_epoch = submitted_epoch + ProposalLeadInPeriod + ProposalVotingPeriod`
- Inserts a maturity touch into `ProposalMaturityBuckets[maturity_epoch]`
- Emits `ProposalSubmitted`

`submit_signed_proposal(domain, item_id, cadence_mode, payload_kind, payload_hash)`:

- Signed submit path for runtime-approved public combinations only, deriving proposer identity from the signer rather than an admin-supplied sponsor
- Reuses the classifier consumed by bounded authority/fee views, rejecting in order: authority, required eligibility, compact preimage status/witness compatibility, duplicate, domain capacity, author-index integrity, author capacity, and exact maturity-bucket capacity before fee transfer
- Admission retains maturity; insertion reuses that admitted value and prechecked bucket after fee collection, with the same bounded active-state insertion and once-only GovXP authorship accounting
- Reads only compact preimage availability/length status plus `PayloadAdmissionWitnesses`; the generic `PreimageFor` value is absent from this call's generated storage proof
- Requires exact witness agreement on hash-keyed semantic identity, byte length, execution authority, schema, and runtime-spec compatibility
- Direct host-executor invocation with an advisory kind returns typed `UnsupportedCall`; missing tactical treasury configuration returns `DispatchFailed`; bounded winner projection returns `ProposalVoteSetFull` on disagreement rather than relying on panic-only assumptions
- `PrimaryEligibleSigned` calls host eligibility before fee/proposal mutation. Eligibility, compatibility, ceilings and treasury identity retain their full provider storage/authentication work despite no generic preimage-body fetch
- Transfers the runtime-configured native opening fee into Fee Sink before creation, emitting `ProposalOpeningFeeCollected` only for a positive fee, then `ProposalSubmitted` after insertion
- Uses transactional semantics so an unexpected late insertion failure rolls back the fee, while every declared admission failure including full maturity capacity happens before fee transfer

`prepare_payload_admission_witness(domain, payload_kind, payload_hash, payload)`:

- Signed preparation accepts `ProposalPayloadBytesOf<T>`, checks compact preimage availability/length and the host's kind ceiling, then passes the complete supplied bytes/hash to `validate_for_witness`; callers never supply witness fields
- Hashing/selected decoding/authority/compatibility belong to the host; preparation's availability/length/ceiling/provider gates precede witness storage, including the returned-length check. Neither bounded payload nor absent generic preimage fetch bounds other provider storage
- Reserves one runtime-configured nonzero native storage deposit from the preparer, stores the depositor and deposit with the derived compact witness under `(payload_hash, (domain, payload_kind))`, and emits `ProposalPayloadAdmissionWitnessPrepared`; a failed refresh preserves the prior witness, reserve, and events exactly
- Successful signed submission consumes the decoded-Some witness and requests unreserve from its stored depositor, not necessarily the proposer. A different preparer reserves first and then requests the old depositor's refund; the same preparer does neither. Ignored unreserve remainder is not a full-refund certificate, and raw deposit coherence remains a separate premise
- Neither path fetches the generic preimage body. Host status ports can still convert legacy status and mutate currency/holds before a later refusal; compatibility may authenticate other full state. Those provider inputs, repeated work and outer rollback belong to the embedding/resource contract, not a proof-size guarantee from compact witness fields

`cast_vote(domain, item_id, vote)`:

- Requires an active proposal
- Stores one ordinary-track vote per account across `ayes / nays / amplifies / approves / reduces`, with Binary/Invoice direction checks and full-target refusal
- Stores one protection-track vote per account in `vetoes / passes`
- Allows the same account to participate once in the ordinary track and once in the protection track for the same item
- Increments cumulative total participation exactly once on the first proposal-level ballot that account casts for that item
- Treats a later protection-track `Veto` or `Pass` ballot as bounded replacement of that account's earlier protection-track side for the same item
- Rejects protection-track ballots once the configured protection window has closed for that proposal
- If a newly updated raw `Veto` tally becomes **strictly greater** than the runtime threshold against the domain's total eligible protection supply, the extrinsic finalizes the proposal immediately as `VetoCancelled`
- `integrity_test` runs under test in two places: `governance_integrity_test_holds_for_the_mock_configuration` exercises the complete assert surface against the mock configuration, and runtime `declared_presets_satisfy_the_governance_integrity_contract` exercises it inside every declared preset's genesis, so the commissioned numbers are checked rather than assumed
- `integrity_test` rejects a configuration whose latest reachable urgent close, `ProposalProtectionPeriod - 1 + ProposalUrgentVotingPeriod`, would outlast the ordinary maturity `ProposalLeadInPeriod + ProposalVotingPeriod`, because such an urgent window would stay open past the bucket that finalizes it
- `current_urgent_authorization` decides after immediate `Veto` cancellation. Non-opted-in pairs use one normalized `Pass` tally and supply observation. For exact opt-in, capture the committed per-source custody amount in the accepted `Pass` ballot and compare one checked bounded sum to the positive current exact supply. Unavailable exact evaluation produces a typed diagnostic without authorizing urgency or undoing an otherwise valid vote. The normalized and exact authorization events use distinct fields and units.
- `schedule_urgent_maturity` attempts to move the ordinary reservation to the urgent close, no earlier than the next epoch and strictly before ordinary maturity. `epoch_service.rs::move_proposal_maturity` reserves the destination, updates `ProposalMaturityReservedAt`, then removes the ordinary touch. A full destination leaves the vote and ordinary reservation intact; `ProposalUrgentAccelerationRefused` reports the retained epoch. `full_urgent_close_bucket_leaves_the_vote_and_ordinary_maturity_intact` verifies ordinary-time finalization without enactment delay, custody reconciliation and one signed release. Authorization shortens the ballot window even when acceleration fails.
- Ballot insertion, governance-lock extension, GovXP participation, urgent authorization, and immediate terminal resolution share one transaction; terminal failure restores exact pre-vote state. The unanimous-`Pass` mock prepares a full terminal-history bucket, verifies the typed refusal before executor invocation and unchanged custody and maturity schedules, then retries in the next epoch and enacts once. This is a finite source regression, not a runtime or physical maximum.
- Primary ballots, frozen/current power views, tallies, derived Invoice positive/leading weights and retained outcome weight fields use `U256`; checked accumulation exposes malformed overflow as `ProposalVoteTallyOverflow`, never saturation. Legal host power fits the embedding contract, including aggregates beyond `u128`.
- `proposal_resolution::primary_approval` computes the exact floor-rounded Perbill ratio in `U256`; resolution retains configured approval/turnout, binary tie rejection and lowest-scalar Invoice ties. Package tests `primary_tally_accepts_aggregate_beyond_u128` and `vote_tally_and_derived_invoice_arithmetic_cover_u128_max_without_saturation` falsify narrowing.
- Veto and fast-track threshold cross-products use `U256` with the exact Perbill denominator. The protection provider's normalized `u64` power and supply are widened only at the pallet boundary; its normalization and strict/inclusive threshold policies are unchanged.
- The later maturity-time protection gate only becomes active once raw `Veto` turnout reaches the runtime dust floor against that same protection supply
- Emits `ProposalVoteCast`

`proposal_resolution.rs::cast_active_proposal_vote` checks the effective primary opening, family and duplicate membership. Its shared `ordinary_proposal_ballot` helper rejects `current_epoch >= effective_primary_close_epoch` with the existing `ProposalPrimaryTrackNotOpen` before context construction/current-power acquisition. It reuses the computed ordinary/urgent close without a new storage read, layer or ABI field. Closing time is independent of whether bounded maturity service has finalized the retained Active item; protection admission is unchanged.

`tests.rs::primary_window_closes_before_current_power_and_publication` covers ordinary Binary/Invoice and publicly authorized urgent Binary directions, zero/positive power and close−1/close/close+1. Last-open preserves exact ballot power; closing refusals are storage no-ops with no ordinary provider call. The unmodified helper returned Ok at close; the guard passes the default/all-feature native property. These are small retained-Active pallet fixtures, not authenticated signed/network history, concrete-host custody integration or physical Weight. The new comparison/refusal path requires affected production resource/artifact qualification.

Current power acquisition is separate from scheduled frozen-ballot folds: primary calls its weighted provider once; protection calls weighted power and then raw power independently. Full-target refusal can occur after both calls. Custody follows the successful full Votes writeback, then aggregate horizon, first participation and VoteCast, before optional terminal resolution; later failure restores state without erasing that work. `unlock_vote_power` uses the retained position amount/horizon and calls the host unlock once before deletion, without rescanning ballots or recomputing eligibility.

Manual winner inference scans Aye/Amplify/Approve/Reduce/Nay against supplied accounts; it is not a policy, time, turnout or complete-winner-set check. Supplied-winner resolution, force resolution and direct `submit_active_proposal` retain their own authority/admission premises rather than inheriting scheduled or signed classifier guarantees. Generated dispatch layers and explicit transactional helpers are distinct even on direct inherent Rust invocation.

Resolution, rejection, and veto cancellation all use one transactional active-state cleanup. Approval releases domain and per-author admission capacity before optional pending enactment, so later enactment success or execution failure does not own or release active capacity again.

### 4. Resolution from weighted votes

`proposal_resolution_state(domain, item_id)` is the shared policy evaluator.
Its order is now:

1. check immediate-threshold cancellation against the domain's live protection supply
2. if the voting window is still open, return `VotingWindowOpen`
3. at/after maturity, check whether raw `Veto` turnout reaches the runtime dust floor and, if it does, evaluate the separate protection-track final gate (`Veto` vs `Pass`) before ordinary ballot policy
4. if protection does not block, evaluate ordinary turnout / approval policy

The shipped protection-track final gate is currently fail-closed once that raw `Veto` floor is met: if `Pass` does not strictly outweigh `Veto`, the proposal resolves through the protection branch instead of ordinary `Aye / Nay` approval. Sub-percent dust `Veto` turnout is intentionally ignored for final-gate activation.

Then:

- `resolve_proposal_from_votes(...)` applies that policy and enforces the voting-window guard
- `force_resolve_proposal_from_votes(...)` applies the same policy but bypasses only the timing guard

That means the admin override is policy-aware, not winner-injection by hand.

### 5. Manual resolve / reject paths

The pallet still keeps narrow admin tools:

- `resolve_proposal(domain, item_id, winners)`
- `reject_proposal(domain, item_id)`

`resolve_proposal(...)` bypasses the stored ballot policy and credits the provided winner set directly, but remains bounded by `MaxWinningVoteAccountsPerCall`.
This is intentionally retained as a recovery / narrow-control surface.

### 6. Auto-finalization on `on_initialize`

`on_initialize` first calls `service_pending_enactments(current_epoch)`, then `service_current_epoch(current_epoch)`, and returns their combined Weight. The chronological worker selects at most one nonempty maturity, finalized-outcome or reward-expiry phase per invocation; the bounded epoch-service description above owns selection and continuation.

The pallet defines no separate `on_idle` or `on_finalize` work hook. Unfinished bounded buckets remain obligations for later initialization calls, not an implicit same-block finalization pass. Executable payload behavior is supplied by the host's `ProposalPayloadExecutor`; its complete cost qualification is separate from the hook's reported Weight.

#### Maturity servicing

For each due proposal touch:

- If the proposal is already gone, skip it
- Try `resolve_active_proposal_from_votes(...)`
- If success, proposal resolves or rejects normally
- If failure, attempt to reschedule into the next epoch and emit `ProposalAutoFinalizationDeferred`

This is the key architectural choice: no full scan of all active proposals every block.

#### Account-expiry servicing

For each due `(domain, account)` touch:

- Rotate the account window to the current epoch
- If `rolling_sum == 0`, delete storage and emit `WinningVoteWindowEvicted`

This keeps reward memory sparse.

#### Finalized-outcome servicing

For each due finalized-outcome touch:

- Delete `FinalizedProposals[(domain, item_id)]` together with its optional execution detail

This enforces bounded recent-history retention.

## Finalized Outcome Retention

Finalized outcomes are recorded from both final paths:

- `resolve_active_proposal(...)` records `Approved { approval: ProposalApproval, enactment: NotAttempted }`
- `reject_active_proposal(...)` records `Rejected { finalized_epoch, reason }`
- `veto_cancel_active_proposal(...)` records `VetoCancelled { finalized_epoch, veto_weight }`

Approved enactment updates only the nested result while preserving the same approval fact:

- `Enacted { epoch }`
- `ExecutionFailed { epoch }`
- `AdvisoryFinalized { epoch }`

`FinalizedProposalRecord.execution_detail` carries only typed success or failure detail. Payload kind, authority, approval epoch, and terminal epoch remain owned by metadata, derived policy, and the finalized outcome rather than being repeated in the detail.

Specification §6.0 separates approval insertion from terminal retention. Pending approvals enter bounded discovery immediately but publish no history-expiry touch. The committed terminal result, including a late result, schedules expiry at:

```text
actual_terminal_epoch + FinalizedProposalOutcomeRetentionEpochs
```

Executor unavailability preserves the pending obligation; approval time is not its history-retention origin. `proposal_execution.rs::{record_finalized_proposal_outcome, admit_terminal_cleanup}` owns this distinction.

This is a deliberate product/engineering compromise:

- Enough retained state for runtime queries and UI recovery
- No permanent on-chain archive inside the kernel pallet

## Identity, Uniqueness, and Retention Semantics

The current pallet does **not** treat `(domain, item_id)` as a permanent archival identity.
Its uniqueness guarantees are bounded by the currently relevant horizons:

1. `ActiveProposals[(domain, item_id)]`
   prevents duplicate live active proposals for the same item
2. `WinningVoteResolutionWindows[domain]`
   prevents the same resolved item from being credited twice while it remains inside the live reward-memory lookback horizon
3. `FinalizedProposals[(domain, item_id)]`
   retains recent finalized status and typed execution detail under one bounded owner

So the real implementation contract is:

> `(domain, item_id)` is unique while it is live or still economically relevant, not forever as chain-archival identity

That means consumers should not assume this pallet alone provides eternal governance history.
If long-lived archival identity is needed, indexers, events, or a future dedicated history surface must carry that burden.

The related state distinction is also important:

- `proposal_resolution_state(...)` describes the current policy result of an **active** proposal
- `proposal_status(...)` returns active state first and only falls back to retained finalized outcome once active proposal storage is gone
- `FinalizedProposals` describes a concluded proposal, but only while retention has not yet expired

## Public Call Surface

| Call | Extrinsic | Role |
| --- | --- | --- |
| `0` | `record_winning_vote` | low-level admin ingress |
| `1` | `record_winning_vote_batch` | bounded admin batch ingress |
| `2` | `submit_proposal` | admin proposal create path |
| `3` | `submit_signed_proposal` | signed create with collected fee |
| `4` | `resolve_proposal` | manual bounded resolution |
| `5` | `reject_proposal` | manual rejection |
| `6` | `cast_vote` | signed ballot |
| `7` | `resolve_proposal_from_votes` | maturity resolution |
| `8` | `requeue_proposal_for_auto_finalization` | deferred-item recovery |
| `9` | `force_resolve_proposal_from_votes` | policy-aware early finalization |
| `10` | `unlock_vote_power` | signed release of one matured transferable source position |
| `11` | `prepare_payload_admission_witness` | bounded typed preimage validation and compact witness preparation |

## Events and Errors

### Events that form the live operational surface

- `ProposalOpeningFeeCollected`: signed public submission paid the opening fee into Fee Sink
- `ProposalPayloadAdmissionWitnessPrepared`: exact hash/domain/kind witness was derived from currently available typed bytes
- `ProposalSubmitted`: active proposal creation, proposer identity, payload metadata, active-count pressure
- `ProposalVoteCast`: bounded ballot ingress with vote epoch, replacement state, and stored track counts
- `GovernanceLockExtended`: account-level lock horizon extension after an accepted ballot
- `ProposalUrgentAuthorized`: `pass_weight` sums widened normalized raw powers (not time-weighted votes); `total_protection_supply` widens the normalized supply to `U256`
- `ProposalExactUrgentAuthorized`: `exact_pass_backing` and `exact_eligible_supply` in the same backing-source base units. Select by event variant, not the shared pair of `U256` field types
- `ProposalExactUrgencyUnavailable`: evaluation lacked supply or backing, or the checked sum overflowed; neither an authorization nor a rejected ballot
- `ProposalResolved`: proposal closure and winner count credited into reward memory
- `ProposalEnactmentScheduled`: approval moved into bounded pending-enactment servicing
- `ProposalExecuted`: executable payload handling succeeded and names the successful payload kind
- `ProposalRuntimeUpgradeAuthorized`: current `L1RootAction` success slice and authorized code hash
- `ProposalParameterChangeExecuted`: current `L2ParameterChange` success slice and bounded parameter identity
- `ProposalTreasurySpendExecuted`: bounded invoice CID, treasury account, beneficiary, asset, base/scalar, target/actual payout, capacity-limited status and settlement
- `ProposalExecutionFailed`: bounded enactment attempted but failed, with payload kind and failure category
- `ProposalAdvisoryFinalized`: non-dispatch advisory finalization as `Intent` or `L2SignalToL1`
- `ProposalRejected`: proposal closure and explicit rejection reason
- `ProposalVetoCancelled`: separate protection track cancelled the proposal without reward credit; `veto_weight` and `pass_weight` report weighted tallies, not the raw threshold operands
- `ProposalAutoFinalizationDeferred`: maturity servicing did not finish cleanly and may need requeue
- `ProposalAutoFinalizationRequeued`: manual recovery of deferred maturity scheduling
- `WinningVoteRecorded`: reward-memory credit for one winner account
- `WinningVoteWindowEvicted`: zero-sum reward-memory eviction after expiry

### Errors that expose real runtime boundaries

- `ProposalAlreadyActive` / `ProposalNotActive`: active-state identity guard
- `ProposalVotingWindowStillOpen`: vote-derived resolution attempted before maturity
- `ProposalVoteAlreadyCast` / `ProposalVoteSetFull` / `ProposalProtectionTrackClosed`: bounded ballot and protection-window guards
- `ExactPassBackingUnavailable`: the opted-in ballot could not capture its position; unlike an evaluation diagnostic, this rejects the dispatch
- `ProposalWinnerSetEmpty`: manual resolution cannot inject an empty winner set
- `ActiveProposalCapReached`: domain-local active proposal budget exhausted
- `ProposalMaturityBucketFull`: auto-finalization scheduling cap hit for one epoch
- `ProposalPreimageWitnessMissing` / `ProposalPreimageWitnessStale`: signed admission lacks current compact evidence or its length/authority/compatibility no longer matches
- `DuplicateWinningVoteItem` / `DuplicateWinningVoteResolutionItem`: live memory uniqueness violation
- `RewardWindowInvariant`: persisted reward-memory width disagrees with the configured lookback
- `FinalizedProposalOutcomeExpiryBucketFull`: finalized-outcome retention expiry cap hit
- `ExpiryBucketFull`: account-expiry scheduling hit its bounded service bucket cap

## Runtime Binding

Current runtime wiring in `template/runtime/src/configs/governance_config.rs`:

- `AdminOrigin = Root`
- `EpochProvider = System::block_number()`
- `ProposalVoteWeightProvider = RuntimeProposalVoteWeightProvider`
- `ProposalTrackPowerProfileProvider = RuntimeProposalTrackPowerProfileProvider`
- `VetoVotePowerProvider = RuntimeVetoVotePowerProvider`
- `WeightInfo = runtime weight bridge`

Current runtime policy values:

- `WinningVoteLookbackEpochs = 3`
- `MaxWinningVotesPerEpoch = 4`
- `MaxWinningVoteItemsPerEpoch = 4`
- `MaxWinningVoteResolutionItemsPerEpoch = 64`
- `MaxWinningVoteAccountsPerCall = 256`
- `MaxActiveProposalsPerDomain = 128`
- `StrategicProposalReserve = 1`
- `MaxActiveProposalsPerAuthor = 16`
- `MaxMaturingProposalsPerEpoch = 4`
- `ProposalVotingPeriod = 7 days` (`100,800` blocks)
- `ProposalLeadInPeriod = 3 days` (`43,200` blocks)
- `ProposalProtectionPeriod = 7 days` (`100,800` blocks)
- `ProposalUrgentVotingPeriod = 1 day` (`14,400` blocks)
- `ProposalEnactmentDelay = 3 days` (`43,200` blocks)
- `ProposalFastTrackPassThreshold = 100%` of eligible protection supply on the current upgrade line
- `ProposalApprovalThreshold = 60%`
- `ProposalVetoThreshold = 50%` of eligible protection supply, strict `>` for immediate cancellation
- `ProposalVetoMinimumVetoTurnout = 1%` of eligible protection supply
- `ProposalMinimumTurnout = 200` weighted units
- `MaxEpochCatchUpPerBlock = 1`
- `MaxMaturingProposalsPerBlock = 2`
- `MaxPendingEnactmentsPerBlock = 4`
- `MaxFinalizedProposalOutcomesPerBlock = 1024`
- `MaxExpiringAccountsPerBlock = 512`
- `FinalizedProposalOutcomeRetentionEpochs = 16`
- `MaxFinalizedProposalOutcomesPerEpoch = 1024`
- `MaxExpiringAccountsPerEpoch = 1024`

The two-proposal maturity bound limits per-hook visits and preserves bounded continuation across later blocks. It does not independently establish complete joint-domain ProofSize or fixed-envelope fit; generated coefficients, host callbacks and enclosing fixed owners require their own qualification. Changing the bound requires re-evaluating `FixedBlockWeight` and maximum signed-call fit.

Extra `cast_vote_urgent_upgrade(c)` records a signed unanimous Pass after administrative submission and synthetic maturity occupancy. Its host must supply a primary submitter with upgrade preimage, a protection voter holding all power, and an immediate upgrade executor. With the last slot free (`c=0`) the terminal touch remains at urgent close; with a full destination (`c=1`) it remains at ordinary maturity. Verification checks the peers, removal of Active and live reservation, absence of pending enactment and agreement of the execution receipt with the version-checked authorization. Neither case applies new code or establishes a maximum ballot population.

Extra `cast_vote_urgent_expiry(c)` starts with the one-voter upgrade setup (`0..=3`). The first pair (`0/1`) leaves one urgent maturity slot free; the second (`2/3`) fills the destination. Only the public Pass call runs inside `#[block]`. With one expiry slot left (`0/2`), verification checks the appended touch, upgrade receipt and stale touch at urgent or ordinary maturity respectively. With full expiry (`1/3`), both paths require `FinalizedProposalOutcomeExpiryBucketFull`, unchanged state root and expiry peers, and no authorization. In case 3 even the acceleration refusal event rolls back. Population is synthetic. These are separate outcomes, not a linear occupancy model or a cost difference attributable solely to scanning a slot.

Cases `4..=7` repeat that matrix at `MaxWinningVoteAccountsPerCall`. `prepare_funded_pass_prefix` requires transferable protection custody and a host helper that can fund distinct peers additively. It funds all peers before the first vote, dispatches all but the last Pass outside the mark, and checks ballot order, per-account positions, policy-specific snapshots and aggregate custody. Only the last vote is recorded. Success verifies its additional position and aggregate balance; refusal restores the prepared prefix through the same root check. This exercises the full Pass vector, not simultaneous maxima of every ballot family. A host without a custody lock skips these cases.

Cases `8..=11` repeat the funded matrix at ordinary primary opening while protection is open. Setup dispatches maximum Aye, Nay and Veto vectors from separate accounts before the funded Pass prefix. The pre-call checks require all three companion lengths at capacity. Case `12` fills Pass too, leaving the measured caller funded but outside custody. Its call must return `ProposalVoteSetFull` with the original root and no upgrade, not the later expiry refusal. These cases require overlapping windows, an earlier urgent close than ordinary maturity, and a host that admits the companion votes. The clock jump and calendar occupancy are prepared inputs, not evidence of block admission.

Extra `cast_vote_urgent_replacement(i,c)` repeats expiry cases 8–12 as `c=0..4`. The caller occupies Veto index `i` in the full source vector. The host must fund that account again after the Pass prefix, raising its custody target. Verification checks the existing position, source ballot, additional transfer target and final custody, or the unchanged root on refusal. The full index range exposes the joint cost of searching and shifting entries. Sampling the first, middle and last positions alone gives no upper bound.

The regular `requeue_proposal_for_auto_finalization` benchmark starts at ordinary maturity with the proposal last in a full source bucket. Every candidate in the forward window is full except the last, which has one slot. Verification checks the exact surviving source peers, destination order and reverse index. Extra `requeue_full_window_refusal` fills that slot too and checks the typed refusal, retained reservation and unchanged storage root. Only the Root dispatch is recorded; synthetic peer occupancy is not a signed history. The extra is outside default generation, so pricing must compare both paths separately. Neither fixture establishes a physical upper.

Every requeue reaching the forward scan reads the active record and reverse reservation. With `W = MaxMaturityReservationWindow`, these are the maximum logical bucket domains and mutation targets, excluding host epoch/event work:

| Path | Bucket domains read | Mutation targets | Evidence |
| --- | --- | --- | --- |
| Last-slot move from a distinct source | `W` candidates plus source | Destination, reverse reservation, source | Regular benchmark |
| Full-window refusal | `W` candidates | None | Extra benchmark |
| Candidate equals indexed source | Up to `W`; selected source is itself a candidate | Selected bucket, reverse reservation; no separate source removal | `admin_requeue_moves_the_indexed_urgent_reservation_only_once` |
| No indexed source | Up to `W`, plus natural bucket if distinct from the chosen slot | Same as the selected move shape; the reverse lookup authenticates absence | `admin_requeue_preserves_the_indexed_source_until_a_forward_slot_exists` |

The regular benchmark selects a free last slot. The mock `admin_requeue_preserves_the_indexed_source_until_a_forward_slot_exists` also covers a full final bucket. With no reservation, four full candidates refuse without mutation. Freeing the last slot restores one visit. Repeating the Root call now finds that indexed touch last in a full bucket, preserves calendar order and emits the same destination.

Root requeue reads only the active proposal record, indexed reservation and maturity buckets; it writes reservation/index buckets and emits its event without reading ballots, resolving an outcome or executing the payload. The regular, full-window, indexed-source and absent-source fixtures are prepared native/mock occupancy rather than reachable history; native SDK rows 840/831 B are unqualified diagnostic observations and do not dominate the fallback read shapes or replace a Q-C qualified-artifact comparison. The full-window refusal scans full candidates, but performs no successful mutation. Read/write domain counts therefore do not prove that either benchmark dominates these functional controls in RefTime or ProofSize, or that presence and absence witnesses have the same cost. A qualified comparison must cover the maximum candidate scans, encoded value shapes and original witnesses together with host epoch/event work, using recorder DB terms rather than summing logical accesses or proof operands.

The `service_maturing_proposals(n)` benchmark seeds one domain with `n` due proposals and verifies they all leave Active in one call. Its advertised upper endpoint is the smaller of the host's per-call limit and per-domain active capacity; the per-call limit is checked against the epoch bucket capacity by `integrity_test`. This ordinary fixture does not cover a full bucket with a retained FIFO remainder.

Both maturity fixtures seed full winner vectors with distinct authors. `seed_maturing_proposals` rotates the serviced prefix through as many disjoint full cohorts as the per-epoch expiry arrival budget permits. The mock's third 256-winner proposal reuses the first cohort: three disjoint groups would request 768 arrivals against 512 and defer the third proposal with `ExpiryArrivalBudgetExhausted`. Unprocessed tail seeds remain distinct. Hosts must support at least one full cohort and enough per-account wins for reuse. Repeated winners do not establish the cost of disjoint histories. The mock unlock fixture separately funds one transferable unit plus the custody account's KeepAlive floor.

Extra `service_maturing_proposals_with_remainder` sets up one full same-domain bucket when it can exceed the per-call limit and confirmation is disabled. It brackets the same maturity helper and checks a finalized FIFO prefix and a still-active tail with byte-identical ballots and unchanged order. It is not part of default Weight generation and does not observe the full initialization hook, joint resource maxima, or a new production coefficient.

Ordinary and invoice-family resolution consume exactly the fixed `ProposalApprovalThreshold` and `ProposalMinimumTurnout`. No adaptive ceiling, progress, or decay policy is reconstructed in views or resolution.

### Vote weight providers

For ordinary `Aye / Nay` voting in normal runtime builds, base balance is still:

```text
Staking::stake_value(domain, account)
```

and the runtime provider transforms raw base units through the piecewise ballot-time Declining Power curve using bounded proposal-time context (`item_id`, `current_epoch`, `submitted_epoch`, `maturity_epoch`, `vote_epoch`). Its `U256` result has no narrow clamp, eligibility cap or supply normalization; only the final rational division floors. The primary provider remains infallible over legal `u128` backing. The production-provider regressions live in `runtime/src/tests/governance_integration_tests.rs` under `production_primary_power`, excluded from benchmark-authority builds; they cover fractional/split power, decay boundaries, custody reuse and normal/urgent/Invoice resolution above `u128` aggregate power.

For protection, `VetoVotePowerProvider` supplies normalized raw power, ballot-time weight and normalized eligible supply. Immediate cancellation uses a strict threshold on frozen raw `Veto` power relative to that supply. The final gate checks the raw turnout floor before comparing weighted `Veto` and `Pass` tallies.

`ProtectionBallot` stores both normalized powers as `u64` and optional exact backing as `Option<U256>`. Only opted-in Pass fills that field. Normalized tallies widen the stored powers to `U256`. Values above the exact `u64` envelope retain one common proportional normalization for account power and total supply, capped at `u64::MAX / 7` so every ordinary Declining Power result remains representable. Independent account/supply saturation is forbidden because it can turn a minority holder into an apparent 100% holder. This separate protection policy does not apply to primary power.

In `runtime-benchmarks` builds, the ordinary provider retains equal weight `1`. The protection provider executes its production balance, issuance, normalization, and Declining Power path against a benchmark-prepared `$VETO` asset; `cast_vote` fills the veto set and exercises immediate cancellation, not a bound on all terminal branches or participation writes.

This demonstrates the project's `Runtime-as-Config` discipline. The pallet does not hardcode one-account-one-vote or an ordinary-ballot staking formula. It keeps ordinary and protection vote-power surfaces runtime-wired rather than baking asset lookup or temporal policy into pallet logic.

The runtime centralizes domain hierarchy, profile identity, and weight behavior through one typed `GovernanceDomainPolicy` declaration and shared consumers in `runtime/src/configs/governance_config.rs`. Protocol `$NTVE + $VETO` governance and tactical `$BLDR + $NTVE` governance therefore stay aligned across tally logic, query identity, and exported domain policy.

The current public surface is intentionally narrow: `governance_domain_policy(domain)` exposes the launch-line ordinary/protection power profiles, but it does not yet attempt to encode richer future class families, execution authorities, or broader constitutional topology beyond the current bounded query contract.

## Current Launch Policy

For the current launch line, the runtime policy is now intentionally frozen to the simplest bounded rule set that already exists in code:

**1. Ballot-time Declining Power.**

Normal runtime builds apply the shipped piecewise `7x -> 1x` curve to ordinary and protection-track ballots. Ordinary `Aye / Nay` derive their base from same-domain `Staking::stake_value(domain, account)`; protection-track `Veto / Pass` use the runtime-declared protection surface for that domain.

For `$BLDR`, the native protection surface adds locked `$NTVE`, locked `stNTVE` converted through the staking exchange rate, and account-level locked `$NTVE/stNTVE` LP converted into conservative native-equivalent `NativeVotePower`.

**2. Domain-scoped hierarchy.**

Protocol / network governance runs as `$NTVE` primary + `$VETO` protection, while `$BLDR` tactical governance runs as `$BLDR` primary + `$NTVE` protection. Both use the same bounded `Veto / Pass` cancellation lane with different base-weight surfaces.

**3. Protection-track cancellation.**

Domain-specific backing enables the first live protection slice. Protocol governance uses the well-known `$VETO` asset class, created at genesis with deterministic metadata and an Asset Registry-owned admin surface. `$BLDR` governance uses locked `$NTVE` / `stNTVE` / `$NTVE/stNTVE` LP-derived native `NativeVotePower`.

One account may vote once in each track on the same item. Later protection replacements use the later ballot epoch, and protection ballots remain admissible until the configured close.

Immediate cancellation requires frozen raw protection power to be **strictly greater** than the threshold against eligible protection supply. Raw `Veto` turnout below `1%` of supply counts as dust; otherwise the gate stays fail-closed unless decline-weighted `Pass` strictly outweighs decline-weighted `Veto`. Veto-cancelled items receive no governance reward-memory credit.

**4. Override and recovery.**

Admin control stays intentionally narrow. `reject_proposal(...)`, policy-aware `force_resolve_proposal_from_votes(...)`, and `requeue_proposal_for_auto_finalization(...)` form the recovery/override surface, with no broader arbitrary override contract.

**5. Finalized history.**

Bounded finalized-outcome retention is sufficient for the kernel pallet. Durable archival history belongs to events, indexers, or a future dedicated history surface rather than unbounded in-kernel storage growth.

Transferable ballot source non-reuse is enforced through `VotePowerCustodyByAccount` and the runtime `VotePowerCustody` adapter. The reference runtime transfers all free `$VETO` or same-domain staking receipt balance into one framework-owned custody account after a ballot is accepted. Later ballots read free plus already-custodied balance with checked addition, reuse that amount across concurrent proposals and `Veto <-> Pass` replacement, and increase the position only from newly free units. Distinct receipt assets retain distinct lock IDs, while domains backed by `$VETO` deliberately share its one aggregate source. The signed `unlock_vote_power` call releases the source after its monotonic maximum horizon.

Runtime regressions independently prove transfer rejection, concurrent reuse, repeated-vote rejection, `Veto <-> Pass` replacement, later-position growth, multiple domain receipt lock IDs, maximum-horizon extension, proportional `U256` normalization through `u128::MAX` supply, and matured release for both `$VETO` and same-domain staking receipts. Deterministic faults immediately after custody lock and unlock transfers prove exact storage-root restoration across voter/custody ledgers, ballots, aggregate positions, governance locks, participation, proposal state, and events. Try-state reconciles each stored position with its governance lock and each represented lock ID's summed positions with the host ledger. A retained transferable ballot needs a covering position only before its proposal's custody horizon; maturity service can leave the frozen ballot in storage after release becomes legal.

## Query and Computation Semantics

### Tally and resolution are derived, not cached

The current pallet does not keep a precomputed weighted tally per proposal.
Instead:

- `cast_vote` freezes primary weight through `ProposalVoteWeightProvider` and requests protection weight and raw power separately through `VetoVotePowerProvider`. `proposal_vote_tally` sums stored weights, not current balances or exact backing. For a live proposal, `account_governance_power_view` widens both current and frozen normalized protection measures to `U256`; the frozen projection does not expose `ProtectionBallot::exact_backing`.
- `proposal_urgent_eligibility` reports only `is_expeditable` for the stored metadata. It neither selects the unit of a tally nor attests unanimity. Interpret authorization by [event variant](#events-that-form-the-live-operational-surface), not by the width of a power field.
- `cast_vote(...)` extends `GovernanceLocks[account].lock_until` to the maximum of its current value and the proposal's effective primary-close horizon, which is the urgent close alone once urgent authorization exists and the ordinary close plus enactment delay otherwise, since urgent resolution never waits out that delay. A ballot cast before urgent authorization keeps the longer ordinary horizon, so the horizon never releases power before the primary close; regression tests `urgent_ballots_lock_only_until_the_urgent_close_without_the_enactment_delay` and its early-ballot and ordinary-path controls cover this. Runtime staking integration uses that horizon to refuse collator-LP, standalone-governance-LP, `$NTVE`, and `stNTVE` unlock requests while the locked position is still custody-backing frozen `NativeVotePower`
- The urgent horizon never shortens a live custody position: aggregate `VotePowerCustodyByAccount` keeps the maximum horizon it has ever accepted, so a post-authorization urgent ballot cannot release an earlier ballot's power before the urgent close runtime staking integration uses that horizon to refuse collator-LP, standalone-governance-LP, `$NTVE`, and `stNTVE` unlock requests while the locked position is still custody-backing frozen `NativeVotePower`
- After ballot admission, `cast_vote(...)` transactionally moves newly exposed transferable `$VETO` or staking receipts into aggregate source custody and extends that source horizon; a transfer failure rolls back the ballot and participation effects
- `unlock_vote_power(lock_id)` transactionally returns the full aggregate source position after its horizon and removes the position; early and unknown releases fail explicitly
- `cast_vote(...)` now already enforces the generic rule that ordinary ballots cannot enter before `primary_open`, while protection-track ballots remain admissible during any configured lead-in
- `proposal_resolution_state(...)` first checks whether frozen raw protection-majority triggers the immediate threshold. After maturity, raw `Veto` turnout must clear the `1%` dust floor before the stored-weight `Veto` versus `Pass` gate applies; only then does the evaluator derive primary state from the family-aware tally.
- Binary families use weighted `Aye / Nay`. Invoice families use `weighted_positive` versus `weighted_nay` with deterministic lowest-scalar tie-breaking across `Amplify / Approve / Reduce`. The current runtime reports `Invoice` for tactical-domain `L2TreasurySpend` in the canonical `$BLDR` domain and `Binary` for every other enabled combination.
- Vote-derived finalization paths reuse the same logic rather than carrying a second hidden policy engine

This keeps the pallet simpler and more honest, but it means tally/resolution cost scales with the bounded ballot-set size rather than O(1) cached counters.

### Status precedence matters

`proposal_status(domain, item_id)` is intentionally a two-step query:

1. if active proposal storage exists, return `Active(...)`
2. otherwise, if bounded retained finalized state exists, return `Finalized(...)`

So a mature proposal that is currently failing policy but has not yet been explicitly finalized still reports as active state, not finalized history.

### Hook cost scales with due buckets, not global state

`on_initialize` services:

- Matured proposals due now
- Finalized outcomes due for expiry now
- Accounts due for winning-vote expiry now

This is the core boundedness win of the pallet: service cost tracks due bucket entries rather than the full active or historical state.

## Governance Read-Model Contract

This subsystem follows the project-wide [`read-model.contract.en.md`](../../../../docs/deos/read-model.contract.en.md) split.

### Canonical on-chain governance projections

The current pallet already provides chain-native reads for known `(domain, item_id)` identities through:

- `active_proposal(domain, item_id)`
- `proposal_votes(domain, item_id)` as low-level active ballot storage, including optional exact Pass backing
- `account_governance_power_view(domain, item_id, account)` for current and frozen power while active
- `proposal_vote_tally(domain, item_id)`
- `proposal_resolution_state(domain, item_id)`
- `active_proposal_ids(domain)`
- `proposal_status(domain, item_id)`
- `proposal_metadata(domain, item_id)`
- `proposal_execution_authority(domain, item_id)`
- `authorized_runtime_upgrade()`
- `proposal_admission_policy_view(domain, payload_kind)`
- `proposal_payload_availability(domain, item_id)`
- `payload_hash_preimage_status(payload_hash)`
- `payload_preimage_note_cost(payload_len)`
- `proposal_primary_track_family(domain, item_id)`
- `proposal_timing(domain, item_id)`
- `proposal_urgent_eligibility(domain, item_id)`
- `proposal_execution_detail(domain, item_id)` while bounded retention still exists
- `proposal_primary_track_tally(domain, item_id)`
- `retained_proposal_winning_primary_option(domain, item_id)` while bounded retention still exists
- `proposal_vote_power_profile(domain, item_id, vote_kind)`
- `finalized_proposal_outcome(domain, item_id)` while bounded retention still exists
- `governance_participation_coefficient(domain, account)`
- `govxp_counters(domain, account)`

These authoritative bounded surfaces cover live proposal detail and meaning, submission authority, opening-fee cost, payload readiness, primary-track family and tally interpretation, retained winner identity, urgent eligibility, status and timing, enactment and execution detail, staking reward memory, and GovXP inputs.

The helper/query contract no longer serves only as internal pallet convenience. Canonical governance view functions export these bounded projections, while raw storage remains an implementation detail except where explicitly named as a stable discovery surface.

### Indexed / materialized governance views

The current pallet intentionally does **not** promise these as permanent or canonical on-chain surfaces:

- full referendum archive
- proposal search/filter across expired items
- historical ballot timelines
- long-range participation analytics
- operator dashboards beyond bounded recent state

Those belong to events plus external indexing/materialization rather than permanent in-kernel storage.

### Current discovery boundary

The live pallet now exposes both bounded active-proposal discovery and bounded recent-finalized discovery for one domain:

- `active_proposal_ids(domain)` returns the current live proposal id set
- `recent_finalized_proposals(domain)` returns newest-first bounded recent-finalized summaries for retained outcomes through one canonical runtime view instead of asking clients to sort raw retained-outcome storage themselves; defensive overbound storage is truncated to the newest configured projection rather than panicking
- `ActiveProposals` and `FinalizedProposals` remain keyed by `(domain, item_id)` underneath those surfaces; recent records also expose that full identity explicitly

That means live proposal discovery and bounded recent-finalized discovery are chain-native today, while full archive/search/filter UX across expired history still belongs to explicit indexed/materialized views. Consumers SHOULD NOT treat ad-hoc iteration over current raw storage topology as the stable product contract.

### Current runtime-upgrade operator path

The current line has one explicit bounded off-browser operator flow:

1. `/scripts/authorized-upgrade-local.sh check` pins one finalized block and compares its runtime code with the selected local candidate
2. the same read-only check requires `PrimaryEligibleSigned` for protocol `L1RootAction` and reports current `$VETO` issuance; zero issuance fails strategic lifecycle readiness closed rather than implying authorization can complete
3. `prepare-authorization` emits candidate-bound stake, exact preimage, compact witness preparation, and signed proposal call data with finalized item/balance/fee checks; it never signs and withholds the protection `Pass` call while lifecycle readiness fails
4. separately approved governance actions may create the proposal and, after legitimate protection power exists, authorize one `code_hash` through `L1RootAction -> System.authorize_upgrade { code_hash }`
5. operators read `authorized_runtime_upgrade()` and the helper classifies the selected code as `awaiting-governance-authorization`, `authorized-hash-mismatch`, or `ready-to-relay-code`
6. at `ready-to-relay-code`, `/scripts/authorized-upgrade-local.sh apply` provides the dedicated relay submit surface and stays plan-only unless `--submit` is passed explicitly

This is intentionally still an off-browser operator flow rather than a browser action. The browser governance surface remains read-only for that second step, while the verifier and relay helper both default to non-submitting behavior.

### Current post-bootstrap relay contract

There is no longer a separate bootstrap superuser owner for the external relay step.
The current contract is narrower and cleaner:

- governance decides _which_ `code_hash` is authorized
- any operator MAY relay the matching code bytes after the verifier reaches `ready-to-relay-code`
- that relay step MUST remain ministerial rather than becoming a second governance veto or reinterpretation surface

This keeps the current line honest: governance owns authorization of upgrade intent, while the later `apply_authorized_upgrade` call is only a transport step for already-authorized bytes.

## Integration Boundary with DEOS Staking

The key exported staking surface is:

- `governance_participation_coefficient(domain, account)`

The pallet also now exports GovXP input observability through:

- `govxp_counters(domain, account)`

In the current runtime, staking maps:

- `reward_governance_domain(asset_id) = asset_id`
- `governance_participation_coefficient(asset_id, account) = Governance::governance_participation_coefficient(asset_id, account)`

The runtime may read this projection at a native-security snapshot boundary. The view rotates a local copy to current epoch and never persists query-time cleanup. Governance itself imports no Staking surface, has no reward-touch callback, and schedules no downstream settlement mutation.

## Validation Surface

The implementation is covered by:

- Pallet tests in `template/pallets/governance/src/tests.rs`
- Runtime integration tests in `template/runtime/src/tests/governance_integration_tests.rs`
- FRAME v2 benchmarks in `template/pallets/governance/src/benchmarking.rs`
- Runtime weight bridge in `template/runtime/src/weights/pallet_governance.rs`
- Try-state reconciliation of reward-window width, rolling sums, epoch vote caps, resolution-window width, per-domain finalized-projection cardinality, and payload-witness key/contract agreement

The production bridge was regenerated with `frame-omni-bencher 0.22.0`, `50` steps, and `20` repeats.

`submit_signed_proposal` measures primary eligibility, compact status/witness admission, opening-fee transfer, and strategic creation with the domain index filled to `MaxActiveProposalsPerDomain - 1`; it charges `675,865,000 / 324,459` plus 138 reads and seven writes. `prepare_payload_admission_witness` measures the maximum valid 262-byte payload and charges `22,419,000 / 3,556` plus two compact-status reads and one witness write. `cast_vote` charges `1,266,312,000 / 656,094` plus 269 reads and 271 writes. `unlock_vote_power` charges `68,096,000 / 6,208` plus five reads and five writes.

The runtime benchmark helper ensures the protocol governance asset and staking pool exist, funds the caller, and stakes it before measurement. Lifecycle benchmarks derive voting and maturity epochs from runtime lead-in and voting-period constants rather than mock-only block numbers.

Extra `cast_vote_invoice(c)` calls the public `cast_vote` inside the FRAME marked block; it adds no `WeightInfo` coefficient. `BenchmarkHelper::prepare_invoice_voter` selects the host's Invoice domain and prepares primary backing plus cancelling protection power before recording. The pallet asserts `Invoice` for `L2TreasurySpend`; it never guesses a generic domain identifier. Existing Binary `cast_vote` remains separate and unchanged.

| Case | Marked call | Verification |
| --- | --- | --- |
| 0 | Initial Reduce into the final free slot | Full Reduce vector retained |
| 1 | Initial Veto into the final free slot | Immediate cancellation and terminal state |
| 2 | Replace the last Pass with Veto | Immediate cancellation and terminal state |
| 3 | Replace Pass into a full Veto vector | Typed `ProposalVoteSetFull`, original root and ballots |
| 4 | Replace Pass, then refuse full terminal-retention bucket | Typed `FinalizedProposalOutcomeExpiryBucketFull`, original root and ballots |

The six Invoice-compatible companion vectors use distinct accounts and full configured geometry except the selected destination gap; Aye is empty. Frozen primary companions carry legal individual `7 × u128::MAX` power, a conservative value-domain overapproximation rather than jointly funded signed history. Protection companions use the host provider and retain its separate raw/temporal normalization. The actual caller runs through configured providers, custody, locks, participation and terminal callbacks; source construction and verification roots are outside recording. `verify_invoice_vote_benchmark(c)` runs the same generated fixture for native host conformance without physical sampling.

These cases do not qualify complete resolution/enactment, cleanup, signed-history reachability, independent DB/proof maxima or physical timing. They do not refresh generated weights, production Wasm or downstream identity pins. Extra metadata visibility is not production numerical acceptance; selection/registry safeguards remain an integration obligation before collection.

Error narrowness is compile-enforced at the preimage adapter boundary: `ProposalPreimageAdmissionError` has one exhaustive conversion into the four validation dispatch errors, and `preimage_admission_error_core_maps_exhaustively_to_dispatch` executes every mapping. Compact witness absence and staleness remain distinct pallet-owned admission errors.

Coverage includes:

- Duplicate item protection
- Pre-fee rejection without mutation for witness/status, author/domain-capacity, and maturity-bucket failures
- Transactional opening-fee, event, proposal, index, maturity, and authorship rollback on a late post-fee counter failure
- State-preserving witness refresh failure and exact signed enactment from the preimage selected by committed proposal hash despite a competing valid payload
- Transactional rollback of late reward-memory batch failures
- Weighted vote-derived outcomes
- Turnout and approval-threshold rejection
- Auto-finalization and retry deferral
- Early force resolution
- Finalized outcome retention and expiry
- Governance participation projection and absence of downstream reward-touch callbacks

## Integrator Checklist

### Canonical read path

For most consumers, query in this order:

1. `active_proposal_ids(domain)` when the product needs the current live proposal list for one domain
2. `recent_finalized_proposals(domain)` when the product needs the bounded retained recent-finalized list for one domain
3. `proposal_status(domain, item_id)` for one known item
4. `proposal_metadata(domain, item_id)` when the product needs the additive payload/cadence scaffold for one item
5. `proposal_execution_authority(domain, item_id)` when the product needs the currently derived execution scope for that item
6. `proposal_payload_availability(domain, item_id)` when the product needs to know whether the stored payload hash is actually backed by a canonical preimage
7. `proposal_timing(domain, item_id)` when the product needs the additive timing scaffold for one live item
8. `proposal_execution_detail(domain, item_id)` when the product needs the retained bounded enactment/advisory detail for one known item
9. `proposal_vote_tally(domain, item_id)` when active-state tally detail is needed
10. `proposal_vote_power_profile(domain, item_id, vote_kind)` when UI or operators need the declared live power-profile identity behind a track
11. `finalized_proposal_outcome(domain, item_id)` only when a consumer explicitly wants the retained finalized record for one known item rather than the bounded list surface or unified status surface

If the product needs archive/search/filter beyond that bounded per-domain recent-finalized surface, keep it explicitly indexed/materialized rather than pretending expired history is still a canonical chain-native list.

### Interpret the state correctly

- `Active(VotingWindowOpen { ... })` -> still inside configured voting period
- `Active(VetoPassing { ... })` -> either the separate protection track already exceeds the immediate-threshold contract or the matured protection-track gate has cleared the raw veto floor and is currently blocking ordinary resolution, but explicit/manual/automatic finalization has not removed proposal storage yet
- `Active(PassingAye | PassingNay)` -> mature and currently passing by policy, but not yet finalized
- `Active(Rejected { ... })` -> mature and currently failing by policy, but not yet finalized
- `PendingEnactment { ... }` -> proposal storage is gone, approval is finalized, and a positive enactment delay is still counting down
- `Finalized(...)` -> proposal storage is gone and a retained finalized outcome still exists without an active pending-enactment delay
- `None` -> no active proposal and no retained finalized outcome remain on-chain

### Watch the deferral surface

If `ProposalAutoFinalizationDeferred` appears, consumers should not treat the proposal as finalized yet.
The proposal may still be active and need either later automatic retry or explicit `requeue_proposal_for_auto_finalization(...)`. In `epoch_service.rs`, administrative recovery reads `ProposalMaturityReservedAt` before `reserve_forward`. The indexed epoch identifies the touch to remove; only unscheduled recovery falls back to the natural epoch. The destination still starts at the later of ordinary maturity and the next epoch. The `admin_requeue_` tests exercise acceleration, repeat moves, a full search window and absent-index recovery without assuming a signed history.

### Do not mistake this pallet for archival history

If UI or analytics need permanent proposal history, index events or maintain an external history store.
The pallet intentionally retains only recent finalized outcomes.

## Current Watchpoints

**1. Launch policy is intentionally narrow and frozen.**

Ordinary `Aye / Nay` applies ballot-time Declining Power to same-domain `Staking::stake_value(...)`. Protocol / network protection-track `Veto / Pass` applies the same curve to the `$VETO` asset. `$BLDR` protection applies it to locked `$NTVE` / `stNTVE` / `$NTVE/stNTVE` LP-derived native `NativeVotePower`.

The policy includes a raw-supply immediate-cancellation gate and a raw `1%` veto dust floor before final protection can activate. It admits protection ballots until the configured close, retains bounded recent outcomes, and exposes a deliberately narrow admin recovery surface. Broader models remain future opt-ins, not hidden implementation debt.

**2. Epochs are block numbers today.**

The launch line runs the public ordinary timing policy directly: `ProposalLeadInPeriod = 3 days`, `ProposalVotingPeriod = 7 days`, `ProposalProtectionPeriod = 7 days`, and `ProposalEnactmentDelay = 3 days`. Expedited eligibility and exact unanimity are separate host decisions; the [reference binding](../../../../docs/deos/actors.integration.en.md#governance-power-representation-and-binding-boundary) distinguishes them.

**3. Auto-finalization is bucket-bounded.**

This avoids global scans, but overloaded maturity epochs can defer and may need explicit requeue by admin.

**4. Finalized outcomes are recent history, not archive history.**

Consumers that need durable historical indexing should not rely on this pallet as permanent storage.

**5. Item identity is bounded, not eternal.**

`(domain, item_id)` is protected across active state and the live reward-memory horizon, but the pallet does not promise permanent archival uniqueness after bounded retention/expiry windows expire.

**6. Ballot cardinality is bounded.**

The pallet targets bounded runtime safety, not large open referendum sets with unbounded voter storage. Adding the protection track widens one proposal's bounded vote-set shape without removing cap discipline.

**7. The first protection-track slice is universal across today's proposals, but still narrow.**

TMCTOL treats the live proposal set as protected, so the separate dual-mode protection track remains universally available today. Richer class families and broader multi-track policy remain future work.

**8. Unified status is deliberately two-phase.**

`proposal_status(...)` returns `Active(Rejected { ... })` or `Active(VetoPassing { ... })` before finalization. Consumers should distinguish policy state from finalized state.

**9. GovXP identity layers beyond the counters-first v1 slice remain out of scope.**

The pallet ships only bounded GovXP input counters. Richer identity layers, any later bounded multiplier policy, delegation semantics, and soulbound reputation policy remain future work.

**10. Invoice observability is bounded; host/artifact qualification remains separate.**

`Config::MaxCidBytes` exposes the shared CID bound. `CidBytesOf<T>` binds the executor receipt, success detail, retained finalization/query and treasury-spend event to that bound; the public records carry CID, treasury account, beneficiary/asset, base/scalar, target/actual amounts and capacity-limited status. The host owns CID parsing, declared-treasury authorization and payout semantics; the generic pallet retains and publishes the executor's typed result under the existing bounded finalization lifecycle.

`ProposalExecutionFailureReason` keeps `InsufficientTreasuryCapacity` distinct from generic dispatch refusal and before `DispatchFailed` in the canonical codec; the codec-order regression checks all variants. Larger records and changed source contracts require host benchmarks, metadata and client agreement before complete specification §6.2 acceptance. Concrete reference realization and remaining gates belong to the [DEOS capital-loop architecture](../../../../docs/deos/core.architecture.en.md#63-second-order-bldr-tmctol-and-capital-loop).

## Conclusion

`pallet-governance` has evolved from a narrow reward-memory helper into a bounded governance kernel with a real proposal lifecycle.
What makes the implementation strong is not breadth, but shape:

- It stays sparse
- It stays bounded
- It keeps policy in runtime wiring
- It gives staking a real governance-derived coefficient surface
- It exposes enough recent state for observability without becoming an archival subsystem

That is exactly the role this pallet is supposed to play inside TMCTOL's two-pallet reward architecture.

---

- `Last Updated`: April 2026
