//! Runtime adapter traits for Actors task execution.

use frame::prelude::*;
use polkadot_sdk::{
  frame_support::PalletId,
  sp_runtime::{DispatchResult, Perbill},
  sp_weights::Weight,
};

use crate::types::AddressEvent;

/// Host-owned validation boundary for System Actor contract topology.
///
/// Generic Actors does not infer product-specific effect graphs. A composing
/// runtime may reject a System contract whose declared host topology would be
/// invalid; User contracts never pass through this boundary.
pub trait SystemActorContractValidator<Contract> {
  fn validate(actor_id: crate::ActorId, contract: &Contract) -> DispatchResult;
}

impl<Contract> SystemActorContractValidator<Contract> for () {
  fn validate(_: crate::ActorId, _: &Contract) -> DispatchResult {
    Ok(())
  }
}

/// Deterministic host-owned derivation of canonical Actor custody accounts.
pub trait SovereignAccountDeriver<AccountId> {
  fn user(pallet_id: PalletId, owner: &AccountId, owner_slot: u8) -> AccountId;
  fn system(pallet_id: PalletId, actor_id: crate::ActorId) -> AccountId;
}

/// Bounded causal accelerator for a committed total-owned asset mutation. Correctness retains the
/// mandatory timed review unless the host separately certifies complete mutation coverage.
pub trait BalanceTransitionIngress<AssetId> {
  fn note_balance_transition(asset: AssetId) -> DispatchResult;
}

/// Minimal authoritative actor context for adapter operations whose policy depends on Actors type.
pub struct ExecutionContext<'a, AccountId> {
  pub actor: &'a AccountId,
  pub actor_type: crate::ActorType,
}

impl<'a, AccountId> ExecutionContext<'a, AccountId> {
  pub const fn new(actor: &'a AccountId, actor_type: crate::ActorType) -> Self {
    Self { actor, actor_type }
  }
}

/// Closed retryability classification supplied by runtime mutation adapters.
#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub enum RetryClass {
  Permanent,
  Temporary,
}

/// Typed Step failure. Unclassified dispatch failures convert to Permanent.
///
/// The concrete cause and independent retry disposition remain one canonical fact
/// from adapter execution through production events and simulation traces.
#[derive(
  Clone, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub struct TaskFailure {
  pub error: DispatchError,
  pub retry: RetryClass,
}

impl TaskFailure {
  pub fn permanent(error: impl Into<DispatchError>) -> Self {
    Self {
      error: error.into(),
      retry: RetryClass::Permanent,
    }
  }

  pub fn temporary(error: impl Into<DispatchError>) -> Self {
    Self {
      error: error.into(),
      retry: RetryClass::Temporary,
    }
  }
}

impl From<DispatchError> for TaskFailure {
  fn from(error: DispatchError) -> Self {
    Self::permanent(error)
  }
}

/// Typed rejection of one certified AddressEvent ingress movement.
///
/// `retry` carries the same closed classification as `TaskFailure`: recoverable
/// queue/wakeup capacity, placement unavailability and machine freeze are Temporary, while monotonic
/// ticket/index exhaustion, topology corruption, invalid provenance, and invariant
/// failure are Permanent. A non-Actors producer maps the same failure to its outer
/// dispatch error, which rejects and rolls back the certified movement.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IngressFailure {
  pub error: DispatchError,
  pub retry: RetryClass,
}

impl IngressFailure {
  pub fn permanent(error: impl Into<DispatchError>) -> Self {
    Self {
      error: error.into(),
      retry: RetryClass::Permanent,
    }
  }

  pub fn temporary(error: impl Into<DispatchError>) -> Self {
    Self {
      error: error.into(),
      retry: RetryClass::Temporary,
    }
  }
}

impl From<IngressFailure> for DispatchError {
  fn from(failure: IngressFailure) -> Self {
    failure.error
  }
}

impl From<IngressFailure> for TaskFailure {
  fn from(failure: IngressFailure) -> Self {
    Self {
      error: failure.error,
      retry: failure.retry,
    }
  }
}

/// Certified typed ingress boundary for Actors AddressEvent semantics (spec 5.3, 6.2).
///
/// `preflight` is read-only and covers lifecycle, funding, trigger, and required
/// placement. `notify` executes exactly once at the host protocol's declared
/// post-movement or transactional-precommit consequence point. Host producers route
/// every movement that claims Actors ingress through this boundary; movement outside
/// the certified-producer inventory is balance-only.
pub trait AddressEventIngress<AccountId, AssetId, Balance> {
  fn preflight(event: &AddressEvent<AccountId, AssetId, Balance>) -> Result<(), IngressFailure>;
  fn notify(event: &AddressEvent<AccountId, AssetId, Balance>) -> Result<(), IngressFailure>;
}

/// No-op fallback for runtimes without Actors ingress: every movement is balance-only.
impl<AccountId, AssetId, Balance> AddressEventIngress<AccountId, AssetId, Balance> for () {
  fn preflight(_: &AddressEvent<AccountId, AssetId, Balance>) -> Result<(), IngressFailure> {
    Ok(())
  }

  fn notify(_: &AddressEvent<AccountId, AssetId, Balance>) -> Result<(), IngressFailure> {
    Ok(())
  }
}

/// Runtime authorization for actors whose stored funding policy is `RuntimePolicy`.
///
/// The pallet handles `OwnerOnly`, `SignedAllowlist`, and `AnyVerifiedIngress` itself. This adapter must
/// default deny and authorize only explicit actor/source pairs over runtime-verified provenance.
#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub enum ScalarObservationState<BlockNumber> {
  Unavailable,
  Uninitialized,
  Fresh {
    value: u128,
    observed_at: BlockNumber,
  },
  Stale,
}

#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub enum CanonicalObservationState {
  Unavailable,
  Uninitialized,
  Available { value: u128, revision: u64 },
}

/// Bounded current-scalar observation reads supplied by the host runtime.
///
/// The provider classifies availability and freshness. Actors never depends on a concrete oracle,
/// history store, producer, or off-chain service through this boundary.
pub trait ObservationProvider<FeedId, BlockNumber> {
  fn current(feed: &FeedId) -> CanonicalObservationState;

  fn observe(
    feed: &FeedId,
    now: BlockNumber,
    max_age_blocks: u32,
  ) -> ScalarObservationState<BlockNumber>;
}

impl<FeedId, BlockNumber> ObservationProvider<FeedId, BlockNumber> for () {
  fn current(_: &FeedId) -> CanonicalObservationState {
    CanonicalObservationState::Unavailable
  }

  fn observe(_: &FeedId, _: BlockNumber, _: u32) -> ScalarObservationState<BlockNumber> {
    ScalarObservationState::Unavailable
  }
}

/// Host-declared reservation check for derived sovereign accounts.
///
/// Actors derives sovereign accounts from a hashed seed; the host MUST reject any derived account
/// that is already a runtime-controlled reserved account (treasury, staking pool, pallet account,
/// and so on) so a sovereign collision with host-reserved identity fails closed in O(1).
pub trait SovereignAccountPolicy<AccountId> {
  fn is_reserved(account: &AccountId) -> bool;
}

impl<AccountId> SovereignAccountPolicy<AccountId> for () {
  fn is_reserved(_: &AccountId) -> bool {
    false
  }
}

pub trait FundingAuthority<AccountId> {
  fn permits(
    actor_id: crate::ActorId,
    owner: &AccountId,
    source: Option<&AccountId>,
    provenance: Option<&crate::FundingProvenance>,
  ) -> bool;
}

impl<AccountId> FundingAuthority<AccountId> for () {
  fn permits(
    _: crate::ActorId,
    _: &AccountId,
    _: Option<&AccountId>,
    _: Option<&crate::FundingProvenance>,
  ) -> bool {
    false
  }
}

/// Host capability gate for the opt-in declarative Actor lifecycle profile.
///
/// The profile is a host decision, not a pallet default: `()` refuses, so a runtime that has not
/// explicitly qualified the complete authority, fee and resource envelope cannot reach any
/// declarative admission, update or storage path. Absence of the gate is never inferred from an
/// omitted `OnUnfunded`, `close_when` or `ParkedBalance` field.
pub trait DeclarativeLifecycleGate {
  /// Whether this host can own declarative lifecycle sidecar storage in any configuration.
  ///
  /// Only a permanently refusing host with no retained sidecars may declare `false`.
  /// Switchable hosts must keep the default even when admission is currently disabled.
  const MAY_HAVE_STATE: bool = true;

  fn enabled() -> bool {
    false
  }

  /// Complete Control after inspection for publishing a Service intent and advancing the
  /// retained turn. No final destruction or Action is included. Missing bounds refuse the turn.
  fn closing_intent_control() -> Option<Weight> {
    None
  }

  /// Additional Control for the post-settlement funding read, monitor update and decision.
  /// A possible Closing publication is admitted separately and charged at most once.
  fn settlement_sample_control() -> Option<Weight> {
    None
  }

  /// Additional maximum for explicit cancellation, Contract replacement or deactivation.
  /// Covers selection, sampling, rollback and retained or appended cleanup. No second Actor fee.
  fn cancel_run_additional_weight() -> Option<Weight> {
    None
  }
}

impl DeclarativeLifecycleGate for () {
  const MAY_HAVE_STATE: bool = false;
}

/// Secures disjoint financial work through host-owned installation/producer fee composition.
/// This is economic backing, independent of current-block Weight admission or state holds.
pub trait FinancialWaitBackingProvider<AccountId, Balance> {
  fn secure_at_time_installation(
    owner: &AccountId,
    actor: crate::ActorRef,
    semantic_contract_id: [u8; 32],
    minimum_fee: Balance,
  ) -> DispatchResult;

  /// Secures one future financial Service inspection/repark before a funded ingress return.
  /// The producer owns payment; no parked-Actor fee, episode renewal or reusable ticket is created.
  /// Success is scoped to this return and must roll back with the enclosing producer transaction.
  /// The ingress Weight port must include this hook and funding operation. Due recovery retains
  /// its independently secured fixed episode allowance; ordinary Step/Close owners remain separate.
  fn secure_funded_ingress_return(
    _source: Option<&AccountId>,
    _provenance: Option<&crate::FundingProvenance>,
    _receipt: crate::FinancialWaitReceipt,
    _minimum_fee: Balance,
  ) -> DispatchResult {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "Financial ingress return backing unavailable",
    ))
  }
}

impl<AccountId, Balance> FinancialWaitBackingProvider<AccountId, Balance> for () {
  fn secure_at_time_installation(
    _: &AccountId,
    _: crate::ActorRef,
    _: [u8; 32],
    _: Balance,
  ) -> DispatchResult {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "AtTime financial-wait backing unavailable",
    ))
  }
}

/// Asset mutations and queries.
///
/// Covers Transfer, Burn, Mint, and balance queries. `mint` is privileged — the
/// pallet rejects Mint tasks for User Actors at creation.
pub trait AssetOps<AccountId, AssetId, Balance> {
  fn transfer(
    from: &AccountId,
    to: &AccountId,
    asset: AssetId,
    amount: Balance,
  ) -> Result<(), TaskFailure>;

  fn burn(who: &AccountId, asset: AssetId, amount: Balance) -> Result<(), TaskFailure>;

  fn mint(to: &AccountId, asset: AssetId, amount: Balance) -> Result<(), TaskFailure>;

  /// Adapter-visible transferable balance before Actors-local fee reservation.
  fn balance(who: &AccountId, asset: AssetId) -> Balance;

  /// Authoritative total ownership used only by parked-balance activation. This must include held,
  /// frozen, or reserved ownership and remain distinct from task-spendable `balance`.
  fn total_balance(who: &AccountId, asset: AssetId) -> Balance;

  fn minimum_balance(asset: AssetId) -> Balance;

  /// Preflights the exact transfer consequence under unchanged ledger state.
  ///
  /// Implementations must account for source withdrawal rules and recipient depositability,
  /// including provider/reference semantics for native balances. Each Transfer is one atomic Task.
  fn preflight_transfer(
    from: &AccountId,
    to: &AccountId,
    asset: AssetId,
    amount: Balance,
  ) -> Result<(), TaskFailure>;
}

/// Runtime-owned non-semantic authority committed by an Actor admission certificate.
#[derive(Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, PartialEq, TypeInfo)]
pub struct AdmissionCertificateAuthority {
  pub runtime_actor_semantics_version: u32,
  pub production_weight_identity: [u8; 32],
  pub body_geometry_version: u32,
  pub configured_bounds_commitment: [u8; 32],
  pub maximum_lifecycle_weight: Weight,
}

impl MaxEncodedLen for AdmissionCertificateAuthority {
  fn max_encoded_len() -> usize {
    2 * u32::max_encoded_len()
      + 2 * <[u8; 32]>::max_encoded_len()
      + crate::types::weight_max_encoded_len()
  }
}

impl AdmissionCertificateAuthority {
  pub fn compose_production_weight_identity(
    control_identity: [u8; 32],
    effect_identity: [u8; 32],
  ) -> [u8; 32] {
    (
      *b"DEOS_ACTOR_PRODUCTION_WEIGHT",
      control_identity,
      effect_identity,
    )
      .using_encoded(frame::hashing::blake2_256)
  }
}

/// Fail-closed host boundary for the exact runtime authority used to admit Actor Contracts.
pub trait AdmissionCertificateAuthorityProvider {
  fn current() -> Option<AdmissionCertificateAuthority>;

  /// Qualified ceiling on total identities (both classes, Active and Dormant) for new User
  /// admission under this exact current authority and the host's complete legal future domain.
  /// This reserves full activation/replacement potential, not measured demand. Return None for
  /// unavailable, stale or out-of-domain qualification. The lookup must be code-static, bounded
  /// and storage-free; qualify its complete creation/refusal/commit cost before enabling it.
  /// Existing identity rights and System creation never consult this optional port.
  fn user_identity_capacity(_authority: AdmissionCertificateAuthority) -> Option<u32> {
    None
  }

  /// Complete additional Control for plain Close-mode Service refusal: bounded source snapshot,
  /// restored-source/ring validation and cursor completion after the Actor worker rolls back.
  /// Added to, never inferred from, the ordinary admitted branch. Includes preparation even on
  /// success; no Actor tariff or retry policy is selected. Missing qualification retains the head.
  /// The lookup is code-static, bounded and storage-free. The host must cover every admitted
  /// plain Close-mode geometry and bind the bound in its production authority/catalog identity.
  fn service_refusal_completion_weight() -> Option<Weight> {
    None
  }

  /// Optional policy-Close supplement; canonical Close does not consult this port.
  /// Policy cleanup uses the compiled `WeightInfo::close_actor_policy_bearing` bound, so this
  /// default alone does not forbid policy-bearing service or destruction.
  fn behavior_close_additional_weight(_behavior: BehaviorControlWeightContext) -> Option<Weight> {
    None
  }

  /// Complete publication work for a prepared financial source. This physical port alone does
  /// not establish finite economic backing or enable public AwaitFunding admission.
  fn financial_wait_entry_weight(_maximum_episode_bytes: u32) -> Option<Weight> {
    None
  }

  /// Complete additional cleanup for optional financial state, excluding ordinary destruction.
  fn financial_wait_close_additional_weight(_maximum_episode_bytes: u32) -> Option<Weight> {
    None
  }

  /// Complete due inspection, including full source loading, ordinary terminal classification
  /// and funded return to Service, excluding terminal destruction.
  /// Missing qualification preserves the source; this port establishes no economic backing.
  fn financial_wait_due_weight(_maximum_episode_bytes: u32) -> Option<Weight> {
    None
  }

  /// Complete additional financial Service inspection, repark and episode-retirement work,
  /// including current-time temporal rearm. Admission also covers reachable namespace cleanup.
  /// Ordinary Step control/effects and final destruction retain their separate owners.
  fn financial_wait_service_weight(_maximum_episode_bytes: u32) -> Option<Weight> {
    None
  }

  /// Complete certified-producer preflight/consequence inspection and funded wait return.
  /// Producers include this owner and reachable lifecycle cleanup in their declared transaction
  /// or effect maximum; this port alone neither admits producer resources nor pays for work.
  fn financial_wait_ingress_weight(_maximum_episode_bytes: u32) -> Option<Weight> {
    None
  }
}

impl AdmissionCertificateAuthorityProvider for () {
  fn current() -> Option<AdmissionCertificateAuthority> {
    None
  }
}

/// Physical geometry and admission bounds for current-Step control pricing.
#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub struct BehaviorControlWeightContext {
  pub policy_bytes: u32,
  pub monitor_bytes: u32,
  pub clauses: u32,
  pub atoms: u32,
  pub metrics: u32,
  pub counter_slots: u32,
  pub requires_clean_cycle: bool,
}

/// Physical geometry of one current Step without policy storage or monitoring.
#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub struct StepControlWeightContext {
  pub cursor: u32,
  pub steps_in_fragment: u32,
  pub opening_tail_chunks: u32,
  pub predicate_evaluation_units: u32,
}

/// Configured ceilings usable before optional policy or monitor storage is read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BehaviorServiceInspectionWeightContext {
  pub maximum_policy_bytes: u32,
  pub maximum_monitor_bytes: u32,
  pub maximum_clauses: u32,
  pub maximum_atoms: u32,
}

/// Runtime-owned maximum Actor-control Weight used by admission before semantic evaluation.
#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub enum StepControlPhase {
  Opening,
  Running,
  Suspended,
}

#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub enum StepControlOutcome {
  Continued,
  Suspended,
  Completed,
  Failed,
}

#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub enum StepControlPlacement {
  None,
  Queue,
  Wakeup,
}

#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub struct StepControlExecution {
  pub phase: StepControlPhase,
  pub outcome: StepControlOutcome,
  pub placement: StepControlPlacement,
  /// Exact Task invocation branch, including zero-fee System receipts.
  pub task_effect: TaskEffectExecution,
  /// Nonzero Action fee collection required for this attempt to commit, separate from effects.
  pub action_fee_collected: bool,
}

/// Economic-only declaration for one complete User Pipeline, independent of physical Step
/// maxima and observed actual metering. The pallet owns Actor semantics and collection.
/// Implementations must be bounded, deterministic and storage-free over the validated Contract
/// and their code-static catalog; they must not select Actor transitions.
pub trait PipelineControlWeightProvider<Contract> {
  /// Bind model/domain, kernel tariff semantics and converter/rounding/denomination dependencies.
  /// An unavailable catalog still has an identity; identity availability is not price availability.
  fn production_weight_identity() -> [u8; 32];

  /// Complete ordinary chargeable Control, including common inspection and selected suffix once,
  /// uniformly over coherent funded/admitted opening states for this Contract and catalog.
  /// Excludes Trigger work, Task effects, Creation-backed destruction and dedicated financial work.
  /// None means unavailable qualification, never zero work or permission for a physical-max fallback.
  fn maximum_pipeline_control_weight(contract: &Contract) -> Option<Weight>;
}

impl<Contract> PipelineControlWeightProvider<Contract> for () {
  fn production_weight_identity() -> [u8; 32] {
    frame::hashing::blake2_256(b"DEOS_ACTOR_PIPELINE_TARIFF_UNAVAILABLE_V1")
  }

  fn maximum_pipeline_control_weight(_: &Contract) -> Option<Weight> {
    None
  }
}

pub trait StepControlWeightProvider<Step> {
  /// Additional complete Service inspection at configured bounds, before any policy companion
  /// read. Separate from inner Step control; charged even when subsequent admission refuses.
  fn maximum_behavior_service_inspection_weight(
    _bounds: BehaviorServiceInspectionWeightContext,
  ) -> Option<Weight> {
    None
  }

  /// Complete zero-Step control for every admitted policy/monitor geometry within these
  /// configured bounds, before either companion is read. This is an admission upper, not a fee
  /// or a replacement for exact zero-Step control pricing. Missing qualification forbids the
  /// optional inspection when financial recovery can reach a policy-bearing zero-Step cycle.
  fn maximum_behavior_zero_step_service_weight(
    _bounds: BehaviorServiceInspectionWeightContext,
  ) -> Option<Weight> {
    None
  }

  fn production_weight_identity() -> Option<[u8; 32]>;
  fn maximum_control_weight(context: StepControlWeightContext, step: &Step) -> Option<Weight>;
  fn actual_control_weight(
    context: StepControlWeightContext,
    step: &Step,
    maximum: Weight,
    execution: StepControlExecution,
  ) -> Option<Weight>;

  /// Complete current-Step control, including authenticated policy work, not a surcharge.
  fn maximum_behavior_control_weight(
    _context: StepControlWeightContext,
    _step: &Step,
    _behavior: BehaviorControlWeightContext,
  ) -> Option<Weight> {
    None
  }

  fn actual_behavior_control_weight(
    _context: StepControlWeightContext,
    _step: &Step,
    _behavior: BehaviorControlWeightContext,
    _maximum: Weight,
    _execution: StepControlExecution,
  ) -> Option<Weight> {
    None
  }

  /// Complete zero-Step Opening/completion control; no Task or Action fee exists.
  fn maximum_behavior_zero_step_control_weight(
    _behavior: BehaviorControlWeightContext,
  ) -> Option<Weight> {
    None
  }

  fn actual_behavior_zero_step_control_weight(
    _behavior: BehaviorControlWeightContext,
    _maximum: Weight,
    _closed: bool,
  ) -> Option<Weight> {
    None
  }
}

impl<Step> StepControlWeightProvider<Step> for () {
  fn production_weight_identity() -> Option<[u8; 32]> {
    None
  }

  fn maximum_control_weight(_: StepControlWeightContext, _: &Step) -> Option<Weight> {
    None
  }

  fn actual_control_weight(
    _: StepControlWeightContext,
    _: &Step,
    _: Weight,
    _: StepControlExecution,
  ) -> Option<Weight> {
    None
  }
}

/// Exact post-dispatch branch owned by one current-Step Task effect.
#[derive(
  Clone, Copy, Debug, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo,
)]
pub enum TaskEffectExecution {
  /// Predicate evaluation, amount resolution, or funding classification ended before the Task
  /// operation was invoked. The exact effect Weight is zero.
  NotInvoked,
  /// The canonical Task operation was invoked, whether it committed or returned a typed failure.
  Invoked,
}

/// Runtime-owned maximum and valid-actual Task-effect Weight authority.
pub trait TaskEffectWeightProvider<Task> {
  fn production_weight_identity() -> Option<[u8; 32]>;
  fn maximum_effect_weight(task: &Task) -> Option<Weight>;
  fn actual_effect_weight(task: &Task, execution: TaskEffectExecution) -> Option<Weight>;
}

impl<Task> TaskEffectWeightProvider<Task> for () {
  fn production_weight_identity() -> Option<[u8; 32]> {
    None
  }

  fn maximum_effect_weight(_: &Task) -> Option<Weight> {
    None
  }

  fn actual_effect_weight(_: &Task, _: TaskEffectExecution) -> Option<Weight> {
    None
  }
}

/// Runtime staking operations. Required only when Stake or Unstake appears in a plan.
pub trait StakingOps<AccountId, AssetId, Balance> {
  fn stake(who: &AccountId, asset: AssetId, amount: Balance) -> Result<(), TaskFailure>;
  fn unstake(who: &AccountId, asset: AssetId, shares: Balance) -> Result<(), TaskFailure>;
  fn share_balance(who: &AccountId, asset: AssetId) -> Balance;
  fn share_asset(asset: AssetId) -> Option<AssetId>;
}

/// Actual committed swap facts returned by the runtime DEX adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DexSwapOutcome<Balance> {
  pub total_amount_in: Balance,
  pub recipient_amount_out: Balance,
}

/// Runtime DEX swap operations.
pub trait DexOps<AccountId, AssetId, Balance> {
  fn swap_exact_in(
    context: ExecutionContext<'_, AccountId>,
    asset_in: AssetId,
    asset_out: AssetId,
    amount_in: Balance,
    slippage_tolerance: Perbill,
  ) -> Result<DexSwapOutcome<Balance>, TaskFailure>;

  fn swap_exact_out(
    context: ExecutionContext<'_, AccountId>,
    asset_in: AssetId,
    asset_out: AssetId,
    amount_out: Balance,
    max_amount_in: Balance,
    slippage_tolerance: Perbill,
  ) -> Result<DexSwapOutcome<Balance>, TaskFailure>;
}

/// Runtime liquidity operations. Required when a liquidity task appears in a plan.
pub trait LiquidityOps<AccountId, AssetId, Balance> {
  /// Resolve the stable ordered asset pair for an admitted LP token. The host owns
  /// pool creation, routing, and the pair registry; an admitted LP token must not be
  /// silently reinterpreted.
  fn lp_assets(lp_asset: AssetId) -> Option<(AssetId, AssetId)>;

  fn add_liquidity(
    who: &AccountId,
    asset_a: AssetId,
    asset_b: AssetId,
    amount_a: Balance,
    amount_b: Balance,
    min_lp_out: Balance,
  ) -> Result<(Balance, Balance, Balance), TaskFailure>;

  fn remove_liquidity(
    who: &AccountId,
    lp_asset: AssetId,
    asset_a: AssetId,
    asset_b: AssetId,
    lp_amount: Balance,
    min_amount_a: Balance,
    min_amount_b: Balance,
  ) -> Result<(Balance, Balance), TaskFailure>;

  fn donate_liquidity(
    who: &AccountId,
    asset_a: AssetId,
    asset_b: AssetId,
    max_amount_a: Balance,
    max_amount_b: Balance,
    max_ratio_error: Perbill,
  ) -> Result<(Balance, Balance), TaskFailure>;
}

/// Fail-closed `AssetOps` fallback for runtimes without asset mutation support.
impl<AccountId, AssetId, Balance: Default> AssetOps<AccountId, AssetId, Balance> for () {
  fn transfer(_: &AccountId, _: &AccountId, _: AssetId, _: Balance) -> Result<(), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "AssetOps not configured",
    )))
  }

  fn burn(_: &AccountId, _: AssetId, _: Balance) -> Result<(), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "AssetOps not configured",
    )))
  }

  fn mint(_: &AccountId, _: AssetId, _: Balance) -> Result<(), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "AssetOps not configured",
    )))
  }

  fn balance(_: &AccountId, _: AssetId) -> Balance {
    Balance::default()
  }

  fn total_balance(_: &AccountId, _: AssetId) -> Balance {
    Balance::default()
  }

  fn minimum_balance(_: AssetId) -> Balance {
    Balance::default()
  }

  fn preflight_transfer(
    _: &AccountId,
    _: &AccountId,
    _: AssetId,
    _: Balance,
  ) -> Result<(), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "AssetOps not configured",
    )))
  }
}

/// Fail-closed `DexOps` fallback for runtimes without DEX support.
impl<AccountId, AssetId, Balance> DexOps<AccountId, AssetId, Balance> for () {
  fn swap_exact_in(
    _: ExecutionContext<'_, AccountId>,
    _: AssetId,
    _: AssetId,
    _: Balance,
    _: Perbill,
  ) -> Result<DexSwapOutcome<Balance>, TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "DexOps not configured",
    )))
  }

  fn swap_exact_out(
    _: ExecutionContext<'_, AccountId>,
    _: AssetId,
    _: AssetId,
    _: Balance,
    _: Balance,
    _: Perbill,
  ) -> Result<DexSwapOutcome<Balance>, TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "DexOps not configured",
    )))
  }
}

/// Fail-closed `LiquidityOps` fallback for runtimes without liquidity support.
impl<AccountId, AssetId, Balance: Default> LiquidityOps<AccountId, AssetId, Balance> for () {
  fn lp_assets(_: AssetId) -> Option<(AssetId, AssetId)> {
    None
  }

  fn add_liquidity(
    _: &AccountId,
    _: AssetId,
    _: AssetId,
    _: Balance,
    _: Balance,
    _: Balance,
  ) -> Result<(Balance, Balance, Balance), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "LiquidityOps not configured",
    )))
  }

  fn remove_liquidity(
    _: &AccountId,
    _: AssetId,
    _: AssetId,
    _: AssetId,
    _: Balance,
    _: Balance,
    _: Balance,
  ) -> Result<(Balance, Balance), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "LiquidityOps not configured",
    )))
  }

  fn donate_liquidity(
    _: &AccountId,
    _: AssetId,
    _: AssetId,
    _: Balance,
    _: Balance,
    _: Perbill,
  ) -> Result<(Balance, Balance), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "LiquidityOps not configured",
    )))
  }
}

/// Fail-closed `StakingOps` fallback for runtimes without staking support.
impl<AccountId, AssetId, Balance: Default> StakingOps<AccountId, AssetId, Balance> for () {
  fn stake(_: &AccountId, _: AssetId, _: Balance) -> Result<(), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "StakingOps not configured",
    )))
  }

  fn unstake(_: &AccountId, _: AssetId, _: Balance) -> Result<(), TaskFailure> {
    Err(TaskFailure::permanent(DispatchError::Other(
      "StakingOps not configured",
    )))
  }

  fn share_balance(_: &AccountId, _: AssetId) -> Balance {
    Balance::default()
  }

  fn share_asset(_: AssetId) -> Option<AssetId> {
    None
  }
}
