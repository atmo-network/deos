# DEOS Vision — Completing the Kernel and Extending Its Capabilities

DEOS should let a team describe how a protocol economy reacts to an event, bound what that reaction may spend, and verify what actually happened. A second team should be able to change the economics without replacing the execution machinery. This is the test for both unfinished work and new capabilities. A version number does not freeze development or grant launch authority.

This strategy fixes the direction and the rules for choosing work. [Core Architecture](./core.architecture.en.md) describes the implementation. Specifications and contracts decide semantics. The repository backlog owns current priorities, dependencies and unresolved decisions. A target here is neither an enabled feature nor evidence of qualification.

## Architectural boundaries

| Owner | What it decides | What cannot follow implicitly |
| --- | --- | --- |
| [Framework and instance](./framework-instance.contract.en.md) | Reusable guarantees, host obligations and the boundary of instance policy | A reference allocation, ticker, founder policy or network becomes kernel law |
| [TMCTOL](./tmctol.specification.en.md) and [Builder Economy](./builder-economy.contract.en.md) | Issuance and liquidity mathematics; the reference composition of funding and work | A floor guarantee, unrestricted treasury debit or an automatic payout |
| [DEOS Actors](../../template/pallets/actors/docs/specification.en.md) | Authorized readiness, one open Cycle, ordered progress, retry and cleanup | A balance credit grants execution, a retry replays a paid prefix or Close sweeps custody |
| [DEOS Oracle](./oracle.integration.en.md) and [DEOS Router](../../template/pallets/router/docs/specification.en.md) | Fresh typed observations and bounded execution against the actual market | Publishing an observation wakes Actors or a quote guarantees a fill |
| [DEOS Governance](../../template/pallets/governance/docs/specification.en.md) and [DEOS Staking](../../template/pallets/staking/docs/specification.en.md) | Authority, deadlines, settlement and the source of stake or rewards | A successful vote bypasses execution bounds or a receipt creates security backing |
| [Block resources](./actors-resource-policy.specification.en.md) and [state witnesses](./state-witness-accounting.contract.en.md) | Admission, metering and attribution across mandatory work, Service and dispatch | A prepaid fee buys future block capacity, or proof sharing supplies CPU credit |
| [Read model](./read-model.contract.en.md) and [Actors control plane](./actors-control-plane.contract.en.md) | Bounded chain truth, authored intent and derived or materialized evidence | Simulation, history or a cached projection becomes consensus authority |

## Design at the boundaries

Prefer one existing owner for each state transition. Name the source of authority, the bounded state it can change, the resources it must admit before mutation, the result that survives a refusal and the observable receipt. If a new requirement cannot fit an owner, demonstrate the failing case before adding storage, an adapter, a queue or a policy language.

- **Autonomous liquidity.** A balance can fund a configured Actor. A valid Trigger and paid Opening give it work. A Step may read a fresh observation and invoke a bounded route. Test stale data, a rejected fill and a successful retry after a committed transfer. The earlier transfer must occur once; the quote, attempted action and actual custody change are distinct facts.
- **Autonomous lifecycle.** A useful new capability lets an owner describe funding, progress and termination together. The [declarative target](./actors.integration.en.md#declarative-actor-lifecycle-target) must distinguish paid readiness from a reserved Cycle and a committed cleanup obligation. A top-up can restore eligibility where allowed; it cannot undo a winning Close. A new lifecycle must reuse canonical placement and leave the ordinary profile independently usable.
- **Collective decisions under load.** Governance, message processing and Actor Service share a finite block. A change that accelerates one lane by starving another fails the system test. Check continuing admissible arrivals, outstanding debt and calendar lag, actual message delivery, refusal costs and the capacity left to ordinary dispatch on the same budget.

These are composition tests, not a requirement to couple the pallets. An independent host must be able to replace a policy or adapter while preserving the promised transition. A cross-system benefit must have a witness at the junction and a regression guard for each participating owner.

## Work admission

| Class | Admission test | Exit |
| --- | --- | --- |
| M — mandatory completion | An enabled path violates a contract, a promised guarantee lacks decisive evidence, or an accepted design has an unfinished obligation | Correct the owner and verify the affected paths, or keep the exact unproved claim blocked |
| N — important new capability | A concrete scenario cannot be expressed safely today, or a simpler composition removes a demonstrated constraint or material cost | Prove the smallest useful end-to-end increment and preserve the baseline; decide wider admission separately |
| D — deferred | The benefit is speculative, duplicates an existing owner, depends on an unselected design or belongs to another milestone | State the observation, decision or dependency that would justify reconsideration |

M and N are both active. Protect custody, consensus agreement, resource containment and paid progress first. An enabled defect takes precedence over an extension touching the same boundary. Otherwise choose a ready item by the concrete outcome it unlocks, then the uncertainty it removes, then the smallest full-path cost of proving it. Prefer a reusable intersection over another isolated feature when their risks are comparable. A blocked measurement does not block unrelated work. A new capability need not wait for a release, and development on it does not make it a release prerequisite.

For N, identify a beneficiary, the failed or missing scenario, the existing owners to compose and a cheaper alternative. Name a measurable gain or a newly expressible behavior, a failure case and a stop rule. A faster helper, extra configuration or an attractive analogy alone does not qualify. If the required policy is unclear, stop at a bounded decision with alternatives and a discriminator. Do not select economic parameters by implementation accident.

## Execution contract

1. **Select.** Take one dependency-ready outcome from the canonical backlog. Pin the source and applicable profile. Separate an unavailable prerequisite from an implementation defect. Do not start another investigation solely because a required input is missing.
2. **Specify.** State the before and after transition, invariant, non-goals, compatibility surface, resource owner and falsifier. For a defect, reproduce it first. For an extension, show the current limitation and a control that must stay unchanged. Amend the owning specification first if the intended contract changes.
3. **Partition.** Give each independent change one writer and a validation boundary. Order coupled work by dependency. A shared type, event, storage shape, generated artifact or consensus transition has one integration owner. A reader may produce an evidence report without editing that surface.
4. **Implement.** Land the smallest coherent behavior with its tests. Include success, the relevant exact boundary, refusal and late rollback. Check authorization, preserved state, events and charged work where applicable. A disabled path still needs a compatibility check for shared types, encoded sizes, generated bindings and callers.
5. **Integrate.** Review the actual diff and run focused checks before shared checks. Verify each required result, not only the runner's final exit. Recheck the tested source identity. Reconcile package architecture, reference integration and client projections only where their truth changed.
6. **Decide.** Remove verified work from the backlog. Narrow a partial result to its remaining obligation. A blocked handoff names the missing input, owner and next executable check. An inconclusive comparison retains the baseline and a specific reopening trigger. A rejected candidate cannot return as a default.

## Small implementation brief

A brief is a handoff for one outcome, not a second plan. Use a backlog identifier and references to the few relevant contracts and tests rather than copying the repository history.

| Field | Required content |
| --- | --- |
| Outcome and basis | Class, dependency, source revision, profile, observable success and non-goals |
| Authority and ownership | Allowed files or returned artifact, protected surfaces, integration owner and escalation boundary |
| Change | Entry point, current behavior, target transition, bounded data and cost, failure and rollback semantics |
| Evidence | First discriminating check, negative control, applicable shared route and evidence that must not be inferred |
| Return | Changed paths, decisive before/after result, failed or unrun checks, remaining risk and exact next input |

Stop a slice if it needs broader authority, a new policy decision, a conflicting writer, or an unqualified change to pricing or consensus limits. Preserve a safe partial result where independently valid. Separate local implementation, host admission, artifact qualification, network operation and publication. None authorizes the next.

## Evidence and stopping rules

A model proves a property under stated assumptions. A native test proves the exercised path. A prepared state does not establish reachability from genesis. A build identifies an artifact. A physical measurement needs the [qualified profile and error policy](./actors-performance-assurance.specification.en.md#18-reference-host-weight-calibration). A live claim needs authenticated observations of the relevant participants. Never promote one category by repeating a weaker check.

Reuse evidence only where its actual inputs, domain and claim still match. On drift rerun the affected check, not every historical experiment. Preserve failures and limits. End a comparison when the predeclared criterion is met, falsified or cannot be decided with the available inputs. Do not relax a limit, change a denominator, remove a failing test or invent a second scheduler to turn an unresolved result into a pass.
