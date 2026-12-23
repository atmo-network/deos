#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

#[cfg(feature = "runtime-benchmarks")]
use alloc::vec::Vec;
use codec::{Decode, Encode};
use frame::prelude::{DecodeWithMemTracking, MaxEncodedLen, TypeInfo};
use frame::traits::StorageVersion;
use polkadot_sdk::frame_support::weights::Weight;

pub use pallet::*;
pub use polkadot_sdk::sp_core::U256;

pub type CidBytesOf<T> = polkadot_sdk::frame_support::BoundedVec<u8, <T as Config>::MaxCidBytes>;

pub trait EpochProvider<Epoch> {
  fn current_epoch() -> Epoch;
}

impl<Epoch: Default> EpochProvider<Epoch> for () {
  fn current_epoch() -> Epoch {
    Default::default()
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProposalVoteContext<ItemId, Epoch> {
  pub item_id: ItemId,
  pub current_epoch: Epoch,
  pub submitted_epoch: Epoch,
  pub maturity_epoch: Epoch,
  pub vote_epoch: Epoch,
}

pub trait ProposalVoteWeightProvider<AccountId, DomainId, ItemId, Epoch> {
  fn vote_weight(
    domain: DomainId,
    context: &ProposalVoteContext<ItemId, Epoch>,
    account: &AccountId,
  ) -> U256;
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalTrackFamily {
  Ordinary,
  Veto,
}

#[derive(
  Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub struct VotePowerCustodyPosition<Balance, Epoch> {
  pub amount: Balance,
  pub lock_until: Epoch,
}

pub trait VotePowerCustody<AccountId, DomainId, LockId, Balance> {
  fn lock_id(_domain: DomainId, _track: ProposalTrackFamily) -> Option<LockId> {
    None
  }

  fn target_amount(
    _domain: DomainId,
    _track: ProposalTrackFamily,
    _account: &AccountId,
    current_locked: Balance,
  ) -> Result<Balance, polkadot_sdk::sp_runtime::DispatchError> {
    Ok(current_locked)
  }

  /// Complete the exact custody transfer or return an error in the enclosing transaction.
  fn lock(
    _account: &AccountId,
    _lock_id: LockId,
    _amount: Balance,
  ) -> polkadot_sdk::sp_runtime::DispatchResult {
    Ok(())
  }

  fn unlock(
    _account: &AccountId,
    _lock_id: LockId,
    _amount: Balance,
  ) -> polkadot_sdk::sp_runtime::DispatchResult {
    Ok(())
  }

  fn custodied_amount(_lock_id: LockId) -> Option<Balance> {
    None
  }

  /// Represent the final position in the exact eligible-supply units for this domain.
  fn exact_protection_backing(
    _domain: DomainId,
    _lock_id: LockId,
    _amount: Balance,
  ) -> Option<U256> {
    None
  }
}

impl<AccountId, DomainId, LockId, Balance> VotePowerCustody<AccountId, DomainId, LockId, Balance>
  for ()
{
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalVotePowerProfile {
  DecliningDirectStake,
  DecliningVetoAsset,
  DecliningNativeStake,
  FlatUrgentDirectStake,
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub struct GovernanceDomainPolicy {
  pub ordinary_power_profile: ProposalVotePowerProfile,
  pub protection_power_profile: ProposalVotePowerProfile,
}

pub trait GovernanceDomainPolicyProvider<DomainId> {
  fn policy(domain: DomainId) -> GovernanceDomainPolicy;
}

pub trait ProposalTrackPowerProfileProvider<DomainId, ItemId> {
  fn power_profile(
    domain: DomainId,
    item_id: ItemId,
    track: ProposalTrackFamily,
  ) -> ProposalVotePowerProfile;
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalPrimaryTrackFamily {
  Binary,
  Invoice,
}

pub trait ProposalPrimaryTrackFamilyProvider<DomainId> {
  fn family(_domain: DomainId, _payload_kind: ProposalPayloadKind) -> ProposalPrimaryTrackFamily {
    ProposalPrimaryTrackFamily::Binary
  }
}

pub trait ProposalUrgentPolicyProvider<DomainId> {
  fn is_expeditable(_domain: DomainId, _payload_kind: ProposalPayloadKind) -> bool {
    false
  }
  fn executes_immediately_on_unanimous_pass(
    _domain: DomainId,
    _payload_kind: ProposalPayloadKind,
  ) -> bool {
    false
  }
  fn requires_exact_unanimity(_domain: DomainId, _payload_kind: ProposalPayloadKind) -> bool {
    false
  }
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalSubmissionAuthority {
  Signed,
  PrimaryEligibleSigned,
  AdminOnly,
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalCapacityLane {
  General,
  Strategic,
}

#[derive(
  Clone,
  Copy,
  Debug,
  Default,
  PartialEq,
  Eq,
  Encode,
  Decode,
  DecodeWithMemTracking,
  MaxEncodedLen,
  TypeInfo,
)]
pub enum EpochServicePhase {
  #[default]
  Maturing,
  FinalizedOutcome,
  RewardExpiry,
}

#[derive(
  Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub struct ProposalAdmissionPolicyView<Balance> {
  pub authority: ProposalSubmissionAuthority,
  pub capacity_lane: ProposalCapacityLane,
  pub capacity_limit: u32,
  pub author_limit: u32,
  pub signed_preimage_required: bool,
  pub opening_fee: Option<Balance>,
}

pub trait ProposalSubmissionAuthorityProvider<DomainId> {
  fn authority(
    _domain: DomainId,
    _payload_kind: ProposalPayloadKind,
  ) -> ProposalSubmissionAuthority {
    ProposalSubmissionAuthority::AdminOnly
  }
}

#[derive(
  Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub struct AuthorizedRuntimeUpgrade<Hash> {
  pub code_hash: Hash,
  pub check_version: bool,
}

pub trait ProposalRuntimeUpgradeAuthorizationProvider<Hash> {
  fn authorized_upgrade() -> Option<AuthorizedRuntimeUpgrade<Hash>> {
    None
  }
}

pub trait ProposalPayloadPreimageNoteCostProvider<Balance> {
  fn note_cost(_payload_len: u32) -> Option<Balance> {
    None
  }
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub struct ProposalPayloadCompatibility {
  pub schema_version: u16,
  pub runtime_spec_version: Option<u32>,
}

#[derive(
  Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub struct ValidatedProposalPayload {
  pub payload_len: u32,
  pub execution_authority: ProposalExecutionAuthority,
  pub compatibility: ProposalPayloadCompatibility,
}

impl<AccountId, DomainId, ItemId, Epoch>
  ProposalVoteWeightProvider<AccountId, DomainId, ItemId, Epoch> for ()
{
  fn vote_weight(
    _domain: DomainId,
    _context: &ProposalVoteContext<ItemId, Epoch>,
    _account: &AccountId,
  ) -> U256 {
    U256::one()
  }
}

impl<DomainId> GovernanceDomainPolicyProvider<DomainId> for () {
  fn policy(_domain: DomainId) -> GovernanceDomainPolicy {
    GovernanceDomainPolicy {
      ordinary_power_profile: ProposalVotePowerProfile::DecliningDirectStake,
      protection_power_profile: ProposalVotePowerProfile::DecliningVetoAsset,
    }
  }
}

impl<DomainId, ItemId> ProposalTrackPowerProfileProvider<DomainId, ItemId> for () {
  fn power_profile(
    _domain: DomainId,
    _item_id: ItemId,
    track: ProposalTrackFamily,
  ) -> ProposalVotePowerProfile {
    match track {
      ProposalTrackFamily::Ordinary => ProposalVotePowerProfile::DecliningDirectStake,
      ProposalTrackFamily::Veto => ProposalVotePowerProfile::DecliningVetoAsset,
    }
  }
}

impl<DomainId> ProposalPrimaryTrackFamilyProvider<DomainId> for () {}

impl<DomainId> ProposalUrgentPolicyProvider<DomainId> for () {}

impl<DomainId> ProposalSubmissionAuthorityProvider<DomainId> for () {}

pub trait ProposalSubmissionEligibilityProvider<AccountId, DomainId> {
  fn has_primary_governance_power(_domain: DomainId, _account: &AccountId) -> bool {
    false
  }
}

impl<AccountId, DomainId> ProposalSubmissionEligibilityProvider<AccountId, DomainId> for () {}

#[cfg(feature = "runtime-benchmarks")]
pub trait BenchmarkHelper<AccountId, DomainId, Hash, LockId, Balance, Cid> {
  fn prepare_maximum_finalized_execution(
    _account: &AccountId,
  ) -> Result<
    (
      DomainId,
      ProposalPayloadKind,
      Hash,
      ProposalExecutionSuccessDetail<AccountId, DomainId, Hash, Cid>,
    ),
    polkadot_sdk::sp_runtime::DispatchError,
  > {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "GovernanceBenchmarkHelperNotConfigured",
    ))
  }

  fn prepare_primary_eligible_submitter(
    account: &AccountId,
  ) -> Result<(DomainId, Hash, Vec<u8>), polkadot_sdk::sp_runtime::DispatchError>;

  fn prepare_maximum_payload_witness(
    account: &AccountId,
  ) -> Result<(DomainId, ProposalPayloadKind, Hash, Vec<u8>), polkadot_sdk::sp_runtime::DispatchError>;

  fn prepare_pending_enactment(
    account: &AccountId,
  ) -> Result<(DomainId, ProposalPayloadKind, Hash), polkadot_sdk::sp_runtime::DispatchError>;

  /// Selects an Invoice domain and prepares primary backing plus cancelling protection power.
  /// This prepares real provider dependencies, not the benchmark's frozen companion history.
  fn prepare_invoice_voter(
    _account: &AccountId,
  ) -> Result<DomainId, polkadot_sdk::sp_runtime::DispatchError> {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "GovernanceInvoiceBenchmarkHelperNotConfigured",
    ))
  }

  fn prepare_protection_voter(
    account: &AccountId,
  ) -> Result<DomainId, polkadot_sdk::sp_runtime::DispatchError>;

  fn prepare_vote_power_custody(
    account: &AccountId,
  ) -> Result<(LockId, Balance), polkadot_sdk::sp_runtime::DispatchError>;
}

#[cfg(feature = "runtime-benchmarks")]
impl<AccountId, DomainId, Hash, LockId, Balance, Cid>
  BenchmarkHelper<AccountId, DomainId, Hash, LockId, Balance, Cid> for ()
{
  fn prepare_primary_eligible_submitter(
    _account: &AccountId,
  ) -> Result<(DomainId, Hash, Vec<u8>), polkadot_sdk::sp_runtime::DispatchError> {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "GovernanceBenchmarkHelperNotConfigured",
    ))
  }

  fn prepare_maximum_payload_witness(
    _account: &AccountId,
  ) -> Result<(DomainId, ProposalPayloadKind, Hash, Vec<u8>), polkadot_sdk::sp_runtime::DispatchError>
  {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "GovernanceBenchmarkHelperNotConfigured",
    ))
  }

  fn prepare_pending_enactment(
    _account: &AccountId,
  ) -> Result<(DomainId, ProposalPayloadKind, Hash), polkadot_sdk::sp_runtime::DispatchError> {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "GovernanceBenchmarkHelperNotConfigured",
    ))
  }

  fn prepare_protection_voter(
    _account: &AccountId,
  ) -> Result<DomainId, polkadot_sdk::sp_runtime::DispatchError> {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "GovernanceBenchmarkHelperNotConfigured",
    ))
  }

  fn prepare_vote_power_custody(
    _account: &AccountId,
  ) -> Result<(LockId, Balance), polkadot_sdk::sp_runtime::DispatchError> {
    Err(polkadot_sdk::sp_runtime::DispatchError::Other(
      "GovernanceBenchmarkHelperNotConfigured",
    ))
  }
}

impl<Hash> ProposalRuntimeUpgradeAuthorizationProvider<Hash> for () {}

impl<Balance> ProposalPayloadPreimageNoteCostProvider<Balance> for () {}

pub trait VetoVotePowerProvider<AccountId, DomainId, ItemId, Epoch> {
  fn vote_weight(
    domain: DomainId,
    context: &ProposalVoteContext<ItemId, Epoch>,
    account: &AccountId,
  ) -> u64;
  fn raw_vote_weight(domain: DomainId, account: &AccountId) -> u64;
  fn total_issuance(domain: DomainId) -> u64;
  fn exact_total_issuance(_domain: DomainId) -> Option<U256> {
    None
  }
}

pub trait ProposalPayloadPreimageProvider<Hash, DomainId> {
  fn have_preimage(hash: &Hash) -> bool;
  fn preimage_requested(hash: &Hash) -> bool;
  fn preimage_len(_hash: &Hash) -> Option<u32> {
    None
  }
  fn validate_for_witness(
    _domain: DomainId,
    _payload_kind: ProposalPayloadKind,
    _hash: &Hash,
    _payload: &[u8],
  ) -> Result<ValidatedProposalPayload, ProposalPreimageAdmissionError> {
    Err(ProposalPreimageAdmissionError::Invalid)
  }

  fn current_compatibility(
    _domain: DomainId,
    _payload_kind: ProposalPayloadKind,
  ) -> Result<
    (ProposalExecutionAuthority, ProposalPayloadCompatibility),
    ProposalPreimageAdmissionError,
  > {
    Err(ProposalPreimageAdmissionError::Incompatible)
  }

  fn payload_length_ceiling(
    _domain: DomainId,
    _payload_kind: ProposalPayloadKind,
  ) -> Result<u32, ProposalPreimageAdmissionError> {
    Err(ProposalPreimageAdmissionError::Incompatible)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProposalPreimageAdmissionError {
  Missing,
  Oversized,
  Invalid,
  Incompatible,
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalParameterChangeSurface {
  RouterFee,
  ActorUserCreationEnabled,
  ActorGlobalCircuitBreaker,
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalTreasurySpendSettlementKind {
  InvoiceScalarTransfer,
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalTreasurySpendScalar {
  Amplify,
  Approve,
  Reduce,
}

#[derive(
  Clone, Copy, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalExecutionFailureReason {
  MissingPreimage,
  InvalidPreimage,
  UnsupportedDomain,
  UnsupportedCall,
  MissingWinningPrimaryOption,
  InsufficientTreasuryCapacity,
  DispatchFailed,
}

#[derive(
  Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalExecutionSuccessDetail<AccountId, DomainId, Hash, Cid> {
  Generic,
  RuntimeUpgradeAuthorized {
    code_hash: Hash,
  },
  ParameterChangeExecuted {
    surface: ProposalParameterChangeSurface,
  },
  TreasurySpendExecuted {
    invoice_cid: Cid,
    treasury_account: AccountId,
    beneficiary: AccountId,
    payout_asset: DomainId,
    base_amount: u128,
    scalar: ProposalTreasurySpendScalar,
    target_amount: u128,
    actual_amount: u128,
    capacity_limited: bool,
    settlement_kind: ProposalTreasurySpendSettlementKind,
  },
}

#[derive(
  Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
)]
pub enum ProposalExecutionDetail<AccountId, DomainId, Hash, Cid> {
  Succeeded(ProposalExecutionSuccessDetail<AccountId, DomainId, Hash, Cid>),
  Failed(ProposalExecutionFailureReason),
}

pub enum ProposalExecutionReceipt<AccountId, DomainId, Hash, Cid> {
  Generic,
  RuntimeUpgradeAuthorized {
    code_hash: Hash,
  },
  ParameterChangeExecuted {
    surface: ProposalParameterChangeSurface,
  },
  TreasurySpendExecuted {
    invoice_cid: Cid,
    treasury_account: AccountId,
    beneficiary: AccountId,
    payout_asset: DomainId,
    base_amount: u128,
    scalar: ProposalTreasurySpendScalar,
    target_amount: u128,
    actual_amount: u128,
    capacity_limited: bool,
    settlement_kind: ProposalTreasurySpendSettlementKind,
  },
}

pub trait ProposalPayloadExecutor<AccountId, DomainId, ItemId, Hash, Cid> {
  fn can_execute(_payload_kind: ProposalPayloadKind) -> bool {
    false
  }
  fn execute(
    _domain: DomainId,
    _item_id: ItemId,
    _payload_kind: ProposalPayloadKind,
    _payload_hash: Hash,
  ) -> Result<
    ProposalExecutionReceipt<AccountId, DomainId, Hash, Cid>,
    ProposalExecutionFailureReason,
  > {
    Ok(ProposalExecutionReceipt::Generic)
  }
}

impl<AccountId, DomainId, ItemId, Epoch> VetoVotePowerProvider<AccountId, DomainId, ItemId, Epoch>
  for ()
{
  fn vote_weight(
    _domain: DomainId,
    _context: &ProposalVoteContext<ItemId, Epoch>,
    _account: &AccountId,
  ) -> u64 {
    0
  }

  fn raw_vote_weight(_domain: DomainId, _account: &AccountId) -> u64 {
    0
  }

  fn total_issuance(_domain: DomainId) -> u64 {
    0
  }
}

impl<Hash, DomainId> ProposalPayloadPreimageProvider<Hash, DomainId> for () {
  fn have_preimage(_hash: &Hash) -> bool {
    false
  }

  fn preimage_requested(_hash: &Hash) -> bool {
    false
  }
}

impl<AccountId, DomainId, ItemId, Hash, Cid>
  ProposalPayloadExecutor<AccountId, DomainId, ItemId, Hash, Cid> for ()
{
}

pub const MAX_EPOCH_CATCH_UP_HARD_LIMIT: u32 = 1;

pub trait WeightInfo {
  fn record_winning_vote() -> Weight;
  fn record_winning_vote_batch(accounts: u32) -> Weight;
  fn submit_proposal() -> Weight;
  fn submit_signed_proposal() -> Weight;
  fn prepare_payload_admission_witness() -> Weight;
  fn cast_vote() -> Weight;
  fn unlock_vote_power() -> Weight;
  fn resolve_proposal(accounts: u32) -> Weight;
  fn resolve_proposal_from_votes(accounts: u32) -> Weight;
  fn force_resolve_proposal_from_votes(accounts: u32) -> Weight;
  fn reject_proposal() -> Weight;
  fn requeue_proposal_for_auto_finalization() -> Weight;
  fn service_epoch_catch_up() -> Weight;
  fn service_maturing_proposals(entries: u32) -> Weight;
  fn service_pending_enactments(entries: u32) -> Weight;
  fn service_finalized_proposal_outcomes(entries: u32) -> Weight;
  fn service_expiring_accounts(entries: u32) -> Weight;
}

impl WeightInfo for () {
  fn record_winning_vote() -> Weight {
    Weight::zero()
  }

  fn record_winning_vote_batch(_accounts: u32) -> Weight {
    Weight::zero()
  }

  fn submit_proposal() -> Weight {
    Weight::zero()
  }

  fn submit_signed_proposal() -> Weight {
    Weight::zero()
  }

  fn prepare_payload_admission_witness() -> Weight {
    Weight::zero()
  }

  fn cast_vote() -> Weight {
    Weight::zero()
  }

  fn unlock_vote_power() -> Weight {
    Weight::zero()
  }

  fn resolve_proposal(_accounts: u32) -> Weight {
    Weight::zero()
  }

  fn resolve_proposal_from_votes(_accounts: u32) -> Weight {
    Weight::zero()
  }

  fn force_resolve_proposal_from_votes(_accounts: u32) -> Weight {
    Weight::zero()
  }

  fn reject_proposal() -> Weight {
    Weight::zero()
  }

  fn requeue_proposal_for_auto_finalization() -> Weight {
    Weight::zero()
  }

  fn service_epoch_catch_up() -> Weight {
    Weight::zero()
  }

  fn service_maturing_proposals(_entries: u32) -> Weight {
    Weight::zero()
  }

  fn service_pending_enactments(_entries: u32) -> Weight {
    Weight::zero()
  }

  fn service_finalized_proposal_outcomes(_entries: u32) -> Weight {
    Weight::zero()
  }

  fn service_expiring_accounts(_entries: u32) -> Weight {
    Weight::zero()
  }
}

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;

mod epoch_service;
mod proposal_execution;
mod proposal_resolution;
mod reward_memory;

const STORAGE_VERSION: StorageVersion = StorageVersion::new(4);

#[frame::pallet]
pub mod pallet {
  use crate::{
    EpochProvider as _, EpochServicePhase, GovernanceDomainPolicyProvider as _,
    ProposalPayloadCompatibility, ProposalPayloadPreimageNoteCostProvider as _,
    ProposalPayloadPreimageProvider as _, ProposalRuntimeUpgradeAuthorizationProvider as _,
    VotePowerCustody as _, WeightInfo as _,
  };
  use codec::{Decode, Encode};
  use frame::prelude::*;
  use polkadot_sdk::frame_support::{
    traits::{Currency, ExistenceRequirement, ReservableCurrency},
    transactional,
  };
  use polkadot_sdk::sp_runtime::{
    FixedU128, Perbill,
    traits::{AtLeast32BitUnsigned, Zero},
  };

  pub type BalanceOf<T> =
    <<T as Config>::Currency as Currency<<T as frame_system::Config>::AccountId>>::Balance;
  pub type ProposalPayloadBytesOf<T> = BoundedVec<u8, <T as Config>::MaxProposalPayloadBytes>;

  #[pallet::config]
  pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
    type AdminOrigin: EnsureOrigin<Self::RuntimeOrigin>;
    type Currency: Currency<Self::AccountId> + ReservableCurrency<Self::AccountId>;
    #[pallet::constant]
    type ProposalOpeningFee: Get<BalanceOf<Self>>;
    #[pallet::constant]
    type PayloadAdmissionWitnessDeposit: Get<BalanceOf<Self>>;
    type ProposalFeeRecipient: Get<Self::AccountId>;
    type DomainId: Parameter + MaxEncodedLen + Member + Copy + Ord + TypeInfo;
    type VotePowerLockId: Parameter + MaxEncodedLen + Member + Copy + Ord + TypeInfo;
    type VotePowerCustody: crate::VotePowerCustody<
        Self::AccountId,
        Self::DomainId,
        Self::VotePowerLockId,
        BalanceOf<Self>,
      >;
    type WinningVoteItemId: Parameter + MaxEncodedLen + Member + Copy + Ord + TypeInfo;
    type Epoch: Parameter
      + MaxEncodedLen
      + Member
      + Copy
      + Ord
      + TypeInfo
      + AtLeast32BitUnsigned
      + Default;
    type EpochProvider: crate::EpochProvider<Self::Epoch>;
    /// Maximum chronological epoch buckets serviced by one `on_initialize` call.
    #[pallet::constant]
    type MaxEpochCatchUpPerBlock: Get<u32>;
    #[pallet::constant]
    type MaxMaturingProposalsPerBlock: Get<u32>;
    #[pallet::constant]
    type MaxPendingEnactmentsPerBlock: Get<u32>;
    #[pallet::constant]
    type MaxFinalizedProposalOutcomesPerBlock: Get<u32>;
    #[pallet::constant]
    type MaxExpiringAccountsPerBlock: Get<u32>;
    #[pallet::constant]
    type WinningVoteLookbackEpochs: Get<u32>;
    #[pallet::constant]
    type MaxWinningVotesPerEpoch: Get<u16>;
    #[pallet::constant]
    type MaxWinningVoteItemsPerEpoch: Get<u32>;
    #[pallet::constant]
    type MaxWinningVoteResolutionItemsPerEpoch: Get<u32>;
    #[pallet::constant]
    type MaxWinningVoteAccountsPerCall: Get<u32>;
    /// Maximum bytes accepted by the bounded payload-witness preparation call.
    #[pallet::constant]
    type MaxProposalPayloadBytes: Get<u32>;
    #[pallet::constant]
    type MaxActiveProposalsPerDomain: Get<u32>;
    /// Capacity withheld from general proposals for protocol-domain strategic ingress.
    #[pallet::constant]
    type StrategicProposalReserve: Get<u32>;
    /// Maximum proposals one author may keep active in one domain.
    #[pallet::constant]
    type MaxActiveProposalsPerAuthor: Get<u32>;
    /// Bounded forward window used when a live proposal has to move its maturity
    /// reservation to a later epoch. Kept separate from the epoch catch-up window so the
    /// reservation search and the cleanup traversal are bounded independently.
    #[pallet::constant]
    type MaxMaturityReservationWindow: Get<u32>;
    #[pallet::constant]
    type MaxMaturingProposalsPerEpoch: Get<u32>;
    #[pallet::constant]
    type MaxPendingEnactments: Get<u32>;
    #[pallet::constant]
    type ProposalVotingPeriod: Get<Self::Epoch>;
    #[pallet::constant]
    type ProposalLeadInPeriod: Get<Self::Epoch>;
    #[pallet::constant]
    type ProposalProtectionPeriod: Get<Self::Epoch>;
    #[pallet::constant]
    type ProposalUrgentVotingPeriod: Get<Self::Epoch>;
    #[pallet::constant]
    type ProposalEnactmentDelay: Get<Self::Epoch>;
    #[pallet::constant]
    type ProposalFastTrackPassThreshold: Get<Perbill>;
    #[pallet::constant]
    type ProposalApprovalThreshold: Get<Perbill>;
    #[pallet::constant]
    type ProposalVetoThreshold: Get<Perbill>;
    #[pallet::constant]
    type ProposalVetoMinimumVetoTurnout: Get<Perbill>;
    #[pallet::constant]
    type ProposalMinimumTurnout: Get<u64>;
    /// Confirm period: number of epochs a passing proposal must sustain approval
    /// before finalization. Zero disables confirm (immediate finalization at maturity).
    #[pallet::constant]
    type ProposalConfirmPeriod: Get<Self::Epoch>;
    #[pallet::constant]
    type FinalizedProposalOutcomeRetentionEpochs: Get<u32>;
    #[pallet::constant]
    type MaxFinalizedProposalOutcomesPerEpoch: Get<u32>;
    #[pallet::constant]
    type MaxRecentFinalizedProposalsPerDomain: Get<u32>;
    #[pallet::constant]
    type MaxExpiringAccountsPerEpoch: Get<u32>;
    type ProposalVoteWeightProvider: crate::ProposalVoteWeightProvider<
        Self::AccountId,
        Self::DomainId,
        Self::WinningVoteItemId,
        Self::Epoch,
      >;
    type GovernanceDomainPolicyProvider: crate::GovernanceDomainPolicyProvider<Self::DomainId>;
    type ProposalTrackPowerProfileProvider: crate::ProposalTrackPowerProfileProvider<Self::DomainId, Self::WinningVoteItemId>;
    type ProposalPrimaryTrackFamilyProvider: crate::ProposalPrimaryTrackFamilyProvider<Self::DomainId>;
    type ProposalUrgentPolicyProvider: crate::ProposalUrgentPolicyProvider<Self::DomainId>;
    type ProposalSubmissionAuthorityProvider: crate::ProposalSubmissionAuthorityProvider<Self::DomainId>;
    type ProposalSubmissionEligibilityProvider: crate::ProposalSubmissionEligibilityProvider<Self::AccountId, Self::DomainId>;
    type ProposalRuntimeUpgradeAuthorizationProvider: crate::ProposalRuntimeUpgradeAuthorizationProvider<Self::Hash>;
    type ProposalPayloadPreimageNoteCostProvider: crate::ProposalPayloadPreimageNoteCostProvider<BalanceOf<Self>>;
    type VetoVotePowerProvider: crate::VetoVotePowerProvider<
        Self::AccountId,
        Self::DomainId,
        Self::WinningVoteItemId,
        Self::Epoch,
      >;
    type ProposalPayloadPreimageProvider: crate::ProposalPayloadPreimageProvider<Self::Hash, Self::DomainId>;
    #[pallet::constant]
    type MaxCidBytes: Get<u32>;
    type ProposalPayloadExecutor: crate::ProposalPayloadExecutor<
        Self::AccountId,
        Self::DomainId,
        Self::WinningVoteItemId,
        Self::Hash,
        crate::CidBytesOf<Self>,
      >;
    #[cfg(feature = "runtime-benchmarks")]
    type BenchmarkHelper: crate::BenchmarkHelper<
        Self::AccountId,
        Self::DomainId,
        Self::Hash,
        Self::VotePowerLockId,
        BalanceOf<Self>,
        crate::CidBytesOf<Self>,
      >;
    type WeightInfo: crate::WeightInfo;
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  #[scale_info(skip_type_params(MaxWinningVoteItemsPerEpoch))]
  pub struct WinningVoteEpochSlot<ItemId, MaxWinningVoteItemsPerEpoch: Get<u32>> {
    pub item_ids: BoundedVec<ItemId, MaxWinningVoteItemsPerEpoch>,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  #[scale_info(skip_type_params(MaxWinningVoteLookbackEpochs, MaxWinningVoteItemsPerEpoch))]
  pub struct WinningVoteWindow<
    Epoch,
    ItemId,
    MaxWinningVoteLookbackEpochs: Get<u32>,
    MaxWinningVoteItemsPerEpoch: Get<u32>,
  > {
    pub last_epoch: Epoch,
    pub epochs: BoundedVec<
      WinningVoteEpochSlot<ItemId, MaxWinningVoteItemsPerEpoch>,
      MaxWinningVoteLookbackEpochs,
    >,
    pub rolling_sum: u32,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  #[scale_info(skip_type_params(
    MaxWinningVoteLookbackEpochs,
    MaxWinningVoteResolutionItemsPerEpoch
  ))]
  pub struct WinningVoteResolutionWindow<
    Epoch,
    ItemId,
    MaxWinningVoteLookbackEpochs: Get<u32>,
    MaxWinningVoteResolutionItemsPerEpoch: Get<u32>,
  > {
    pub last_epoch: Epoch,
    pub epochs: BoundedVec<
      WinningVoteEpochSlot<ItemId, MaxWinningVoteResolutionItemsPerEpoch>,
      MaxWinningVoteLookbackEpochs,
    >,
  }

  #[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub struct ParticipationTotals {
    pub total_participations: u64,
    pub winning_participations: u64,
  }

  #[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub struct ProposalAuthorshipTotals {
    pub authored_proposals: u64,
    pub successful_authored_proposals: u64,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct GovXpCounters {
    pub rolling_winning_participation: u32,
    pub total_participations: u64,
    pub total_winning_participations: u64,
    pub total_authored_proposals: u64,
    pub total_successful_authored_proposals: u64,
  }

  #[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub enum ProposalVoteKind {
    Aye,
    Nay,
    Amplify,
    Approve,
    Reduce,
    Veto,
    Pass,
  }

  #[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub enum VetoCancellationMode {
    ImmediateThreshold,
    TrackOutcome,
  }

  #[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub enum ProposalRejectionReason {
    AdminRejected,
    NoVotes,
    VoteTie,
    TurnoutBelowMinimum,
    ApprovalThresholdNotMet,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProposalVoteTally {
    pub aye_voters: u32,
    pub nay_voters: u32,
    pub amplify_voters: u32,
    pub approve_voters: u32,
    pub reduce_voters: u32,
    pub veto_voters: u32,
    pub pass_voters: u32,
    pub aye_weight: U256,
    pub nay_weight: U256,
    pub amplify_weight: U256,
    pub approve_weight: U256,
    pub reduce_weight: U256,
    pub veto_weight: U256,
    pub pass_weight: U256,
    pub turnout_weight: U256,
    pub veto_turnout_weight: U256,
  }

  #[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub enum ProposalPrimaryTrackOption {
    Aye,
    Nay,
    Amplify,
    Approve,
    Reduce,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub enum ProposalPrimaryTrackTally {
    Binary {
      aye_voters: u32,
      nay_voters: u32,
      aye_weight: U256,
      nay_weight: U256,
      turnout_weight: U256,
      leading_option: Option<ProposalPrimaryTrackOption>,
    },
    Invoice {
      amplify_voters: u32,
      approve_voters: u32,
      reduce_voters: u32,
      nay_voters: u32,
      amplify_weight: U256,
      approve_weight: U256,
      reduce_weight: U256,
      nay_weight: U256,
      positive_weight: U256,
      turnout_weight: U256,
      leading_positive_option: Option<ProposalPrimaryTrackOption>,
      leading_positive_weight: U256,
    },
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub enum ProposalResolutionState<Epoch> {
    VotingWindowOpen {
      current_epoch: Epoch,
      maturity_epoch: Epoch,
    },
    VetoPassing {
      veto_weight: U256,
      pass_weight: U256,
      mode: VetoCancellationMode,
    },
    PassingAye,
    PassingAmplify,
    PassingApprove,
    PassingReduce,
    PassingNay,
    Confirming {
      confirm_started_epoch: Epoch,
      confirm_end_epoch: Epoch,
    },
    Rejected {
      reason: ProposalRejectionReason,
    },
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProposalIdentity<DomainId, ItemId> {
    pub domain: DomainId,
    pub item_id: ItemId,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProposalApproval<Epoch> {
    pub approved_epoch: Epoch,
    pub winner_count: u32,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub enum ProposalEnactmentOutcome<Epoch> {
    NotAttempted,
    Enacted { epoch: Epoch },
    ExecutionFailed { epoch: Epoch },
    AdvisoryFinalized { epoch: Epoch },
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub enum FinalizedProposalOutcome<Epoch> {
    Approved {
      approval: ProposalApproval<Epoch>,
      enactment: ProposalEnactmentOutcome<Epoch>,
    },
    Rejected {
      finalized_epoch: Epoch,
      reason: ProposalRejectionReason,
    },
    VetoCancelled {
      finalized_epoch: Epoch,
      veto_weight: U256,
    },
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct FinalizedProposalRecord<AccountId, DomainId, Hash, Epoch, Cid> {
    pub outcome: FinalizedProposalOutcome<Epoch>,
    pub execution_detail: Option<crate::ProposalExecutionDetail<AccountId, DomainId, Hash, Cid>>,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub enum ProposalStatus<Epoch> {
    Active(ProposalResolutionState<Epoch>),
    PendingEnactment {
      approval: ProposalApproval<Epoch>,
      enactment_epoch: Epoch,
    },
    Finalized(FinalizedProposalOutcome<Epoch>),
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct RecentFinalizedProposal<AccountId, DomainId, ItemId, Hash, Epoch, Cid> {
    pub identity: ProposalIdentity<DomainId, ItemId>,
    pub finalization: FinalizedProposalRecord<AccountId, DomainId, Hash, Epoch, Cid>,
  }

  #[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub enum ProposalCadenceMode {
    Ordinary,
    Fast,
  }

  #[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub enum ProposalPayloadKind {
    L1RootAction,
    L2TreasurySpend,
    L2ParameterChange,
    Intent,
    L2SignalToL1,
  }

  #[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub enum ProposalExecutionAuthority {
    Root,
    DomainTreasury,
    DomainParameters,
    NonExecutable,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProposalMetadata<Hash> {
    pub cadence_mode: ProposalCadenceMode,
    pub payload_kind: ProposalPayloadKind,
    pub payload_hash: Hash,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct PayloadHashPreimageStatus {
    pub have_preimage: bool,
    pub preimage_requested: bool,
    pub payload_len: Option<u32>,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProposalPayloadAdmissionWitness<DomainId, AccountId, Balance> {
    pub domain: DomainId,
    pub payload_kind: ProposalPayloadKind,
    pub payload_len: u32,
    pub execution_authority: ProposalExecutionAuthority,
    pub compatibility: ProposalPayloadCompatibility,
    pub depositor: AccountId,
    pub deposit: Balance,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ActiveProposal<Epoch> {
    pub submitted_epoch: Epoch,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProposalTiming<Epoch> {
    pub submitted_epoch: Epoch,
    pub protection_open_epoch: Epoch,
    pub protection_close_epoch: Epoch,
    pub ordinary_primary_open_epoch: Epoch,
    pub ordinary_primary_close_epoch: Epoch,
    pub urgent_primary_open_epoch: Option<Epoch>,
    pub urgent_primary_close_epoch: Option<Epoch>,
    pub effective_primary_open_epoch: Epoch,
    pub effective_primary_close_epoch: Epoch,
    pub pending_enactment_epoch: Option<Epoch>,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProposalBallot<AccountId, Epoch> {
    pub account: AccountId,
    pub vote_epoch: Epoch,
    pub weight: U256,
    pub raw_power: U256,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProtectionBallot<AccountId, Epoch> {
    pub account: AccountId,
    pub vote_epoch: Epoch,
    pub weight: u64,
    pub raw_power: u64,
    pub exact_backing: Option<U256>,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct GovernanceLock<Epoch> {
    pub lock_until: Epoch,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct ProposalFrozenBallot<Epoch> {
    pub vote: ProposalVoteKind,
    pub vote_epoch: Epoch,
    pub weight: U256,
    pub raw_power: U256,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  pub struct AccountGovernancePowerView<Epoch> {
    pub governance_lock_until: Option<Epoch>,
    pub ordinary_power_profile: crate::ProposalVotePowerProfile,
    pub protection_power_profile: crate::ProposalVotePowerProfile,
    pub current_ordinary_weight: U256,
    pub current_protection_weight: U256,
    pub current_protection_raw_power: U256,
    pub frozen_ordinary_ballot: Option<ProposalFrozenBallot<Epoch>>,
    pub frozen_protection_ballot: Option<ProposalFrozenBallot<Epoch>>,
  }

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  #[scale_info(skip_type_params(MaxProposalVotesPerDirection))]
  pub struct ProposalVotes<AccountId, Epoch, MaxProposalVotesPerDirection: Get<u32>> {
    pub ayes: BoundedVec<ProposalBallot<AccountId, Epoch>, MaxProposalVotesPerDirection>,
    pub nays: BoundedVec<ProposalBallot<AccountId, Epoch>, MaxProposalVotesPerDirection>,
    pub amplifies: BoundedVec<ProposalBallot<AccountId, Epoch>, MaxProposalVotesPerDirection>,
    pub approves: BoundedVec<ProposalBallot<AccountId, Epoch>, MaxProposalVotesPerDirection>,
    pub reduces: BoundedVec<ProposalBallot<AccountId, Epoch>, MaxProposalVotesPerDirection>,
    pub vetoes: BoundedVec<ProtectionBallot<AccountId, Epoch>, MaxProposalVotesPerDirection>,
    pub passes: BoundedVec<ProtectionBallot<AccountId, Epoch>, MaxProposalVotesPerDirection>,
  }

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub struct VetoCancellation {
    pub veto_weight: U256,
    pub pass_weight: U256,
    pub mode: VetoCancellationMode,
  }

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub struct UrgentAuthorization {
    pub pass_weight: U256,
    pub total_protection_supply: U256,
    pub execute_immediately: bool,
    pub exact: bool,
  }

  #[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
  )]
  pub enum ExactUrgencyUnavailable {
    Supply,
    Backing,
    TallyOverflow,
  }

  pub type MaturingProposalTouch<DomainId, ItemId> = ProposalIdentity<DomainId, ItemId>;
  pub type FinalizedProposalTouch<DomainId, ItemId> = ProposalIdentity<DomainId, ItemId>;

  #[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, MaxEncodedLen, TypeInfo,
  )]
  #[scale_info(skip_type_params(MaxExpiringAccountsPerEpoch))]
  pub struct ExpiringAccountTouch<DomainId, AccountId> {
    pub domain: DomainId,
    pub account: AccountId,
  }

  #[pallet::pallet]
  #[pallet::storage_version(crate::STORAGE_VERSION)]
  pub struct Pallet<T>(_);

  #[pallet::genesis_config]
  #[derive(frame::prelude::DefaultNoBound)]
  pub struct GenesisConfig<T: Config> {
    #[serde(skip)]
    pub _marker: core::marker::PhantomData<T>,
  }

  #[pallet::genesis_build]
  impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
    fn build(&self) {
      crate::STORAGE_VERSION.put::<Pallet<T>>();
    }
  }

  #[pallet::storage]
  #[pallet::getter(fn winning_vote_window)]
  pub type WinningVoteWindows<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::AccountId,
    WinningVoteWindow<
      T::Epoch,
      T::WinningVoteItemId,
      T::WinningVoteLookbackEpochs,
      T::MaxWinningVoteItemsPerEpoch,
    >,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn participation_totals)]
  pub type ParticipationTotalsByAccount<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::AccountId,
    ParticipationTotals,
    ValueQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn proposal_authorship_totals)]
  pub type ProposalAuthorshipTotalsByAccount<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::AccountId,
    ProposalAuthorshipTotals,
    ValueQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn winning_vote_resolution_window)]
  pub type WinningVoteResolutionWindows<T: Config> = StorageMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    WinningVoteResolutionWindow<
      T::Epoch,
      T::WinningVoteItemId,
      T::WinningVoteLookbackEpochs,
      T::MaxWinningVoteResolutionItemsPerEpoch,
    >,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn active_proposal)]
  pub type ActiveProposals<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    ActiveProposal<T::Epoch>,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn proposal_author)]
  pub type ProposalAuthorsByItem<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    T::AccountId,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn proposal_metadata)]
  pub type ProposalMetadataByItem<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    ProposalMetadata<T::Hash>,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn proposal_votes)]
  pub type ProposalVotesByItem<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    ProposalVotes<T::AccountId, T::Epoch, T::MaxWinningVoteAccountsPerCall>,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn governance_lock)]
  pub type GovernanceLocks<T: Config> =
    StorageMap<_, Blake2_128Concat, T::AccountId, GovernanceLock<T::Epoch>, OptionQuery>;

  #[pallet::storage]
  #[pallet::getter(fn vote_power_custody)]
  pub type VotePowerCustodyByAccount<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::AccountId,
    Blake2_128Concat,
    T::VotePowerLockId,
    crate::VotePowerCustodyPosition<BalanceOf<T>, T::Epoch>,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn active_proposal_ids)]
  pub type ActiveProposalIdsByDomain<T: Config> = StorageMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    BoundedVec<T::WinningVoteItemId, T::MaxActiveProposalsPerDomain>,
    ValueQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn proposal_maturity_bucket)]
  pub type ProposalMaturityBuckets<T: Config> = StorageMap<
    _,
    Blake2_128Concat,
    T::Epoch,
    BoundedVec<
      MaturingProposalTouch<T::DomainId, T::WinningVoteItemId>,
      T::MaxMaturingProposalsPerEpoch,
    >,
    ValueQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn finalized_proposal)]
  pub type FinalizedProposals<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    FinalizedProposalRecord<T::AccountId, T::DomainId, T::Hash, T::Epoch, crate::CidBytesOf<T>>,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn proposal_winning_primary_option)]
  pub type ProposalWinningPrimaryOptionByItem<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    crate::ProposalPrimaryTrackOption,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn proposal_urgent_authorized_at)]
  pub type ProposalUrgentAuthorizedAt<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    T::Epoch,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn proposal_pending_enactment_at)]
  pub type ProposalPendingEnactmentAt<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    T::Epoch,
    OptionQuery,
  >;

  /// Bounded discovery authority for retained approvals and terminal outcomes.
  #[pallet::storage]
  #[pallet::getter(fn finalized_proposal_ids)]
  pub type FinalizedProposalIdsByDomain<T: Config> = StorageMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    BoundedVec<T::WinningVoteItemId, T::MaxRecentFinalizedProposalsPerDomain>,
    ValueQuery,
  >;

  #[pallet::storage]
  pub type PendingEnactments<T: Config> = StorageValue<
    _,
    BoundedVec<FinalizedProposalTouch<T::DomainId, T::WinningVoteItemId>, T::MaxPendingEnactments>,
    ValueQuery,
  >;

  #[pallet::storage]
  pub type PendingEnactmentCursor<T: Config> = StorageValue<_, u32, ValueQuery>;

  /// Epoch at which a proposal entered the confirm period.
  /// Present only when `ProposalConfirmPeriod > 0` and the proposal is sustaining approval.
  #[pallet::storage]
  pub type ProposalConfirmStartedAt<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    T::Epoch,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn finalized_proposal_outcome_expiry_bucket)]
  pub type FinalizedProposalOutcomeExpiryBuckets<T: Config> = StorageMap<
    _,
    Blake2_128Concat,
    T::Epoch,
    BoundedVec<
      FinalizedProposalTouch<T::DomainId, T::WinningVoteItemId>,
      T::MaxFinalizedProposalOutcomesPerEpoch,
    >,
    ValueQuery,
  >;

  /// Arrival reservations already made inside `epoch`.
  ///
  /// One scalar pair keeps the shared per-epoch arrival budget bounded by state,
  /// not by history: every resolution and ballot path that can schedule an expiry
  /// touch draws from it, so an administrative path cannot schedule work the
  /// epoch cannot serve. A new epoch resets the pair on the first reservation.
  #[pallet::storage]
  #[pallet::getter(fn expiry_arrival_reservations)]
  pub type ExpiryArrivalReservations<T: Config> = StorageValue<_, (T::Epoch, u32), ValueQuery>;

  #[pallet::storage]
  #[pallet::getter(fn expiry_bucket)]
  pub type ExpiryBuckets<T: Config> = StorageMap<
    _,
    Blake2_128Concat,
    T::Epoch,
    BoundedVec<ExpiringAccountTouch<T::DomainId, T::AccountId>, T::MaxExpiringAccountsPerEpoch>,
    ValueQuery,
  >;

  /// The epoch whose maturity bucket currently holds this proposal's live reservation.
  ///
  /// One proposal owns at most one live reservation. The index is released when the touch is
  /// consumed, when a terminal transition ends the proposal, and when no continuation inside
  /// the bounded reservation window could be reserved, so an absent entry means the proposal
  /// has no scheduled service date rather than a silently dropped deadline.
  #[pallet::storage]
  #[pallet::getter(fn proposal_scheduled_maturity_epoch)]
  pub type ProposalMaturityReservedAt<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::DomainId,
    Blake2_128Concat,
    T::WinningVoteItemId,
    T::Epoch,
    OptionQuery,
  >;

  #[pallet::storage]
  #[pallet::getter(fn last_processed_epoch)]
  pub type LastProcessedEpoch<T: Config> = StorageValue<_, T::Epoch, ValueQuery>;

  #[pallet::storage]
  #[pallet::getter(fn epoch_service_phase)]
  pub type CurrentEpochServicePhase<T: Config> = StorageValue<_, EpochServicePhase, ValueQuery>;

  #[pallet::storage]
  #[pallet::getter(fn payload_admission_witness)]
  pub type PayloadAdmissionWitnesses<T: Config> = StorageDoubleMap<
    _,
    Blake2_128Concat,
    T::Hash,
    Blake2_128Concat,
    (T::DomainId, ProposalPayloadKind),
    ProposalPayloadAdmissionWitness<T::DomainId, T::AccountId, BalanceOf<T>>,
    OptionQuery,
  >;

  #[pallet::event]
  #[pallet::generate_deposit(pub(super) fn deposit_event)]
  pub enum Event<T: Config> {
    ProposalPayloadAdmissionWitnessPrepared {
      payload_hash: T::Hash,
      domain: T::DomainId,
      payload_kind: ProposalPayloadKind,
      payload_len: u32,
      execution_authority: ProposalExecutionAuthority,
      compatibility: ProposalPayloadCompatibility,
    },
    ProposalOpeningFeeCollected {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      proposer: T::AccountId,
      amount: BalanceOf<T>,
    },
    ProposalSubmitted {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      proposer: T::AccountId,
      cadence_mode: ProposalCadenceMode,
      payload_kind: ProposalPayloadKind,
      payload_hash: T::Hash,
      epoch: T::Epoch,
      active_count: u32,
    },
    ProposalVoteCast {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      account: T::AccountId,
      vote: ProposalVoteKind,
      replaced_vote: Option<ProposalVoteKind>,
      vote_epoch: T::Epoch,
      aye_count: u32,
      nay_count: u32,
      veto_count: u32,
      pass_count: u32,
    },
    GovernanceLockExtended {
      account: T::AccountId,
      previous_lock_until: Option<T::Epoch>,
      new_lock_until: T::Epoch,
    },
    VotePowerCustodyUpdated {
      account: T::AccountId,
      lock_id: T::VotePowerLockId,
      previous_amount: BalanceOf<T>,
      new_amount: BalanceOf<T>,
      lock_until: T::Epoch,
    },
    VotePowerCustodyReleased {
      account: T::AccountId,
      lock_id: T::VotePowerLockId,
      amount: BalanceOf<T>,
    },
    ProposalUrgentAuthorized {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      authorization_epoch: T::Epoch,
      pass_weight: U256,
      total_protection_supply: U256,
    },
    ProposalExactUrgentAuthorized {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      authorization_epoch: T::Epoch,
      exact_pass_backing: U256,
      exact_eligible_supply: U256,
    },
    ProposalExactUrgencyUnavailable {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      reason: ExactUrgencyUnavailable,
    },
    /// Urgency was authorized but the accelerated deadline could not be reserved. The ordinary
    /// ballot cutoff and the ordinary auto-finalization epoch remain in force.
    ProposalUrgentAccelerationRefused {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      authorization_epoch: T::Epoch,
      reserved_maturity_epoch: Option<T::Epoch>,
    },
    ProposalAutoFinalizationDeferred {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      epoch: T::Epoch,
      rescheduled: bool,
    },
    ProposalAutoFinalizationRequeued {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      epoch: T::Epoch,
      maturity_epoch: T::Epoch,
    },
    ProposalConfirmStarted {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      confirm_started_epoch: T::Epoch,
      confirm_end_epoch: T::Epoch,
    },
    ProposalConfirmReset {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      epoch: T::Epoch,
    },
    ProposalResolved {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      epoch: T::Epoch,
      winner_count: u32,
      active_count: u32,
    },
    ProposalEnactmentScheduled {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      finalized_epoch: T::Epoch,
      enactment_epoch: T::Epoch,
    },
    ProposalExecuted {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      approved_epoch: T::Epoch,
      executed_epoch: T::Epoch,
      authority: ProposalExecutionAuthority,
      payload_kind: ProposalPayloadKind,
    },
    ProposalRuntimeUpgradeAuthorized {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      approved_epoch: T::Epoch,
      executed_epoch: T::Epoch,
      code_hash: T::Hash,
    },
    ProposalParameterChangeExecuted {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      approved_epoch: T::Epoch,
      executed_epoch: T::Epoch,
      surface: crate::ProposalParameterChangeSurface,
    },
    ProposalTreasurySpendExecuted {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      approved_epoch: T::Epoch,
      executed_epoch: T::Epoch,
      invoice_cid: crate::CidBytesOf<T>,
      treasury_account: T::AccountId,
      beneficiary: T::AccountId,
      payout_asset: T::DomainId,
      base_amount: u128,
      scalar: crate::ProposalTreasurySpendScalar,
      target_amount: u128,
      actual_amount: u128,
      capacity_limited: bool,
      settlement_kind: crate::ProposalTreasurySpendSettlementKind,
    },
    ProposalExecutionFailed {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      approved_epoch: T::Epoch,
      failed_epoch: T::Epoch,
      authority: ProposalExecutionAuthority,
      payload_kind: ProposalPayloadKind,
      reason: crate::ProposalExecutionFailureReason,
    },
    ProposalAdvisoryFinalized {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      approved_epoch: T::Epoch,
      finalized_epoch: T::Epoch,
      payload_kind: ProposalPayloadKind,
    },
    ProposalRejected {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      epoch: T::Epoch,
      reason: ProposalRejectionReason,
      active_count: u32,
    },
    ProposalVetoCancelled {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      epoch: T::Epoch,
      veto_weight: U256,
      pass_weight: U256,
      mode: VetoCancellationMode,
      active_count: u32,
    },
    WinningVoteRecorded {
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      account: T::AccountId,
      epoch: T::Epoch,
      epoch_count: u16,
      rolling_sum: u32,
    },
    WinningVoteWindowEvicted {
      domain: T::DomainId,
      account: T::AccountId,
      epoch: T::Epoch,
    },
  }

  #[pallet::error]
  pub enum Error<T> {
    ZeroLookbackWindow,
    ProposalAlreadyActive,
    ProposalAlreadyFinalized,
    FinalizedProposalIndexFull,
    ProposalNotActive,
    ProposalWinnerSetEmpty,
    ProposalVotingWindowStillOpen,
    ProposalPrimaryTrackNotOpen,
    ProposalVoteAlreadyCast,
    ProposalVoteKindNotAllowedForPrimaryTrackFamily,
    ProposalSubmissionNotAllowedForSignedOrigin,
    ProposalSubmitterNotPrimaryEligible,
    ProposalPreimageMissing,
    ProposalPreimageOversized,
    ProposalPreimageInvalid,
    ProposalPreimageIncompatible,
    ProposalPreimageWitnessMissing,
    ProposalPreimageWitnessStale,
    InsufficientProposalOpeningFeeBalance,
    ProposalVoteSetFull,
    ProposalVoteTallyOverflow,
    ExactPassBackingUnavailable,
    ProposalProtectionTrackClosed,
    VotePowerCustodyTargetDecreased,
    VotePowerCustodyTransferMismatch,
    VotePowerCustodyNotFound,
    VotePowerCustodyLockActive,
    ActiveProposalCapReached,
    ActiveProposalAuthorCapReached,
    ActiveProposalAuthorMissing,
    ActiveProposalCountUnderflow,
    ProposalMaturityBucketFull,
    PendingEnactmentsFull,
    FinalizedProposalOutcomeExpiryBucketFull,
    ZeroProposalVotingPeriod,
    EpochVoteCapReached,
    DuplicateWinningVoteItem,
    DuplicateWinningVoteResolutionItem,
    DuplicateWinningVoteAccount,
    WinningVoteItemSetFull,
    WinningVoteResolutionItemSetFull,
    RewardCounterOverflow,
    RewardWindowInvariant,
    ExpiryBucketFull,
    /// The shared per-epoch arrival budget is exhausted before this work could
    /// be reserved. Authority is unchanged; the work is refused instead of
    /// being scheduled beyond what the epoch can serve.
    ExpiryArrivalBudgetExhausted,
    /// A scheduling call named an epoch older than the recorded reservation
    /// epoch. Epochs only move forward, so this is an invariant violation and
    /// the shared counter must not be reset for the older bucket.
    ExpiryArrivalBudgetOutOfOrder,
    EpochArithmeticOverflow,
    ProposalMetadataMissing,
    FinalizedProposalMissing,
    ProposalExecutionNotPending,
  }

  #[pallet::hooks]
  impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
    fn on_initialize(_n: BlockNumberFor<T>) -> Weight {
      Self::service_pending_enactments(T::EpochProvider::current_epoch()).saturating_add(
        Self::service_current_epoch(T::EpochProvider::current_epoch()),
      )
    }

    #[cfg(feature = "try-runtime")]
    fn try_state(_n: BlockNumberFor<T>) -> Result<(), polkadot_sdk::sp_runtime::TryRuntimeError> {
      Self::do_try_state()
    }

    fn integrity_test() {
      assert!(
        T::WinningVoteLookbackEpochs::get() > 0,
        "WinningVoteLookbackEpochs must be nonzero"
      );
      assert!(
        !T::PayloadAdmissionWitnessDeposit::get().is_zero(),
        "PayloadAdmissionWitnessDeposit must be nonzero"
      );
      assert!(
        T::FinalizedProposalOutcomeRetentionEpochs::get() > 0,
        "terminal history retention must be nonzero",
      );
      assert!(
        T::MaxEpochCatchUpPerBlock::get() == crate::MAX_EPOCH_CATCH_UP_HARD_LIMIT,
        "MaxEpochCatchUpPerBlock must equal the one-epoch measured service bound"
      );
      assert!(
        T::MaxMaturingProposalsPerBlock::get() > 0
          && T::MaxMaturingProposalsPerBlock::get() <= T::MaxMaturingProposalsPerEpoch::get()
          && T::MaxPendingEnactmentsPerBlock::get() > 0
          && T::MaxPendingEnactmentsPerBlock::get() <= T::MaxPendingEnactments::get()
          && T::MaxFinalizedProposalOutcomesPerBlock::get() > 0
          && T::MaxFinalizedProposalOutcomesPerBlock::get()
            <= T::MaxFinalizedProposalOutcomesPerEpoch::get()
          && T::MaxExpiringAccountsPerBlock::get() > 0
          && T::MaxExpiringAccountsPerBlock::get() <= T::MaxExpiringAccountsPerEpoch::get(),
        "epoch service per-block bounds must be nonzero and fit their bucket capacities"
      );
      for per_epoch_bound in [
        T::MaxMaturingProposalsPerEpoch::get(),
        T::MaxFinalizedProposalOutcomesPerEpoch::get(),
        T::MaxExpiringAccountsPerEpoch::get(),
      ] {
        assert!(
          T::MaxEpochCatchUpPerBlock::get()
            .checked_mul(per_epoch_bound)
            .is_some(),
          "epoch catch-up entry component must fit u32"
        );
      }
      assert!(
        T::MaxWinningVoteAccountsPerCall::get() > 0,
        "MaxWinningVoteAccountsPerCall must admit one account"
      );
      let required_recent_finalized_capacity = T::FinalizedProposalOutcomeRetentionEpochs::get()
        .checked_mul(T::MaxFinalizedProposalOutcomesPerEpoch::get());
      assert!(
        required_recent_finalized_capacity.is_some(),
        "finalized proposal retention capacity must fit u32"
      );
      assert!(
        T::MaxRecentFinalizedProposalsPerDomain::get()
          >= required_recent_finalized_capacity.unwrap_or(u32::MAX),
        "MaxRecentFinalizedProposalsPerDomain must cover the full retained finalized-outcome horizon"
      );
      assert!(
        T::StrategicProposalReserve::get() > 0
          && T::StrategicProposalReserve::get() < T::MaxActiveProposalsPerDomain::get(),
        "StrategicProposalReserve must reserve a nonzero strict subset of domain capacity"
      );
      let general_proposal_capacity = T::MaxActiveProposalsPerDomain::get()
        .checked_sub(T::StrategicProposalReserve::get())
        .unwrap_or(0);
      assert!(
        T::MaxActiveProposalsPerAuthor::get() > 0
          && T::MaxActiveProposalsPerAuthor::get() < general_proposal_capacity,
        "MaxActiveProposalsPerAuthor must be a nonzero strict subset of general domain capacity"
      );
      assert!(
        T::WinningVoteLookbackEpochs::get()
          .checked_mul(u32::from(T::MaxWinningVotesPerEpoch::get()))
          .is_some(),
        "maximum rolling winning-participation count must fit u32"
      );
      // Urgent authorization stays available while the protection track is open, so the latest
      // urgent close is one epoch before the protection close plus the urgent voting period. It must
      // not outlast the ordinary maturity, or an urgent proposal would keep its primary window open
      // past the very bucket that finalizes it.
      let latest_urgent_close = Self::epoch_to_u32(T::ProposalProtectionPeriod::get())
        .ok()
        .map(|protection| protection.saturating_sub(1))
        .zip(Self::epoch_to_u32(T::ProposalUrgentVotingPeriod::get()).ok())
        .and_then(|(protection, urgent)| protection.checked_add(urgent));
      let ordinary_close = Self::epoch_to_u32(T::ProposalLeadInPeriod::get())
        .ok()
        .zip(Self::epoch_to_u32(T::ProposalVotingPeriod::get()).ok())
        .and_then(|(lead_in, voting)| lead_in.checked_add(voting));
      assert!(
        latest_urgent_close
          .zip(ordinary_close)
          .is_some_and(|(urgent, ordinary)| urgent <= ordinary),
        "urgent close horizon must not outlast the ordinary close, and both periods must fit the u32 epoch domain"
      );
    }
  }

  #[pallet::call]
  impl<T: Config> Pallet<T> {
    #[pallet::call_index(0)]
    #[pallet::weight(T::WeightInfo::record_winning_vote())]
    pub fn record_winning_vote(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      account: T::AccountId,
    ) -> DispatchResult {
      T::AdminOrigin::ensure_origin(origin)?;
      Self::ingest_winning_vote_resolution(domain, item_id, account)
    }

    #[pallet::call_index(1)]
    #[pallet::weight(T::WeightInfo::record_winning_vote_batch(accounts.len() as u32))]
    pub fn record_winning_vote_batch(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      accounts: BoundedVec<T::AccountId, T::MaxWinningVoteAccountsPerCall>,
    ) -> DispatchResult {
      T::AdminOrigin::ensure_origin(origin)?;
      Self::ingest_winning_vote_resolution_batch(domain, item_id, accounts)
    }

    #[pallet::call_index(2)]
    #[pallet::weight(T::WeightInfo::submit_proposal())]
    #[transactional]
    pub fn submit_proposal(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      proposer: T::AccountId,
      cadence_mode: ProposalCadenceMode,
      payload_kind: ProposalPayloadKind,
      payload_hash: T::Hash,
    ) -> DispatchResult {
      T::AdminOrigin::ensure_origin(origin)?;
      let admission = Self::classify_proposal_admission(
        domain,
        item_id,
        &proposer,
        payload_kind,
        &payload_hash,
        false,
      )?;
      Self::submit_active_proposal(
        domain,
        item_id,
        proposer,
        ProposalMetadata {
          cadence_mode,
          payload_kind,
          payload_hash,
        },
        admission,
      )
    }

    #[pallet::call_index(3)]
    #[pallet::weight(T::WeightInfo::submit_signed_proposal())]
    #[transactional]
    pub fn submit_signed_proposal(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      cadence_mode: ProposalCadenceMode,
      payload_kind: ProposalPayloadKind,
      payload_hash: T::Hash,
    ) -> DispatchResult {
      let proposer = ensure_signed(origin)?;
      let admission = Self::classify_proposal_admission(
        domain,
        item_id,
        &proposer,
        payload_kind,
        &payload_hash,
        true,
      )?;
      let opening_fee = admission.opening_fee.unwrap_or_default();
      if !opening_fee.is_zero() {
        T::Currency::transfer(
          &proposer,
          &T::ProposalFeeRecipient::get(),
          opening_fee,
          ExistenceRequirement::KeepAlive,
        )
        .map_err(|_| Error::<T>::InsufficientProposalOpeningFeeBalance)?;
        Self::deposit_event(Event::ProposalOpeningFeeCollected {
          domain,
          item_id,
          proposer: proposer.clone(),
          amount: opening_fee,
        });
      }
      Self::submit_active_proposal(
        domain,
        item_id,
        proposer,
        ProposalMetadata {
          cadence_mode,
          payload_kind,
          payload_hash,
        },
        admission,
      )?;
      let witness = PayloadAdmissionWitnesses::<T>::take(payload_hash, (domain, payload_kind))
        .ok_or(Error::<T>::ProposalPreimageWitnessMissing)?;
      let _ = T::Currency::unreserve(&witness.depositor, witness.deposit);
      Ok(())
    }

    #[pallet::call_index(11)]
    #[pallet::weight(T::WeightInfo::prepare_payload_admission_witness())]
    #[transactional]
    pub fn prepare_payload_admission_witness(
      origin: OriginFor<T>,
      domain: T::DomainId,
      payload_kind: ProposalPayloadKind,
      payload_hash: T::Hash,
      payload: ProposalPayloadBytesOf<T>,
    ) -> DispatchResult {
      let preparer = ensure_signed(origin)?;
      ensure!(
        T::ProposalPayloadPreimageProvider::have_preimage(&payload_hash),
        Error::<T>::ProposalPreimageMissing
      );
      let payload_len =
        u32::try_from(payload.len()).map_err(|_| Error::<T>::ProposalPreimageOversized)?;
      ensure!(
        T::ProposalPayloadPreimageProvider::preimage_len(&payload_hash) == Some(payload_len),
        Error::<T>::ProposalPreimageInvalid
      );
      let payload_length_ceiling =
        T::ProposalPayloadPreimageProvider::payload_length_ceiling(domain, payload_kind)
          .map_err(Self::proposal_preimage_admission_error)?;
      ensure!(
        payload_len <= payload_length_ceiling,
        Error::<T>::ProposalPreimageOversized
      );
      let validated = T::ProposalPayloadPreimageProvider::validate_for_witness(
        domain,
        payload_kind,
        &payload_hash,
        payload.as_slice(),
      )
      .map_err(Self::proposal_preimage_admission_error)?;
      ensure!(
        validated.payload_len == payload_len,
        Error::<T>::ProposalPreimageInvalid
      );
      let existing = PayloadAdmissionWitnesses::<T>::get(payload_hash, (domain, payload_kind));
      let deposit = T::PayloadAdmissionWitnessDeposit::get();
      ensure!(!deposit.is_zero(), Error::<T>::ProposalPreimageInvalid);
      if existing
        .as_ref()
        .is_none_or(|witness| witness.depositor != preparer)
      {
        T::Currency::reserve(&preparer, deposit)
          .map_err(|_| Error::<T>::InsufficientProposalOpeningFeeBalance)?;
      }
      if let Some(previous) = existing {
        if previous.depositor != preparer {
          let _ = T::Currency::unreserve(&previous.depositor, previous.deposit);
        }
      }
      let witness = ProposalPayloadAdmissionWitness {
        domain,
        payload_kind,
        payload_len: validated.payload_len,
        execution_authority: validated.execution_authority,
        compatibility: validated.compatibility,
        depositor: preparer,
        deposit,
      };
      PayloadAdmissionWitnesses::<T>::insert(payload_hash, (domain, payload_kind), &witness);
      Self::deposit_event(Event::ProposalPayloadAdmissionWitnessPrepared {
        payload_hash,
        domain,
        payload_kind,
        payload_len: witness.payload_len,
        execution_authority: witness.execution_authority,
        compatibility: witness.compatibility,
      });
      Ok(())
    }

    #[pallet::call_index(4)]
    #[pallet::weight(T::WeightInfo::resolve_proposal(winners.len() as u32))]
    pub fn resolve_proposal(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      winners: BoundedVec<T::AccountId, T::MaxWinningVoteAccountsPerCall>,
    ) -> DispatchResult {
      T::AdminOrigin::ensure_origin(origin)?;
      let winning_primary_option = ProposalVotesByItem::<T>::get(domain, item_id)
        .as_ref()
        .and_then(|votes| Self::infer_winning_primary_option_from_winners(votes, &winners));
      Self::resolve_active_proposal(domain, item_id, winners, winning_primary_option)
    }

    #[pallet::call_index(5)]
    #[pallet::weight(T::WeightInfo::reject_proposal())]
    pub fn reject_proposal(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> DispatchResult {
      T::AdminOrigin::ensure_origin(origin)?;
      Self::reject_active_proposal(domain, item_id, ProposalRejectionReason::AdminRejected)
    }

    #[pallet::call_index(6)]
    #[pallet::weight(T::WeightInfo::cast_vote())]
    pub fn cast_vote(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      vote: ProposalVoteKind,
    ) -> DispatchResult {
      let account = ensure_signed(origin)?;
      Self::cast_active_proposal_vote(domain, item_id, account, vote)
    }

    #[pallet::call_index(7)]
    #[pallet::weight(T::WeightInfo::resolve_proposal_from_votes(
      T::MaxWinningVoteAccountsPerCall::get()
    ))]
    pub fn resolve_proposal_from_votes(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> DispatchResult {
      T::AdminOrigin::ensure_origin(origin)?;
      Self::resolve_active_proposal_from_votes(domain, item_id)
    }

    #[pallet::call_index(8)]
    #[pallet::weight(T::WeightInfo::requeue_proposal_for_auto_finalization())]
    pub fn requeue_proposal_for_auto_finalization(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> DispatchResult {
      T::AdminOrigin::ensure_origin(origin)?;
      Self::requeue_active_proposal_for_auto_finalization(domain, item_id)
    }

    #[pallet::call_index(9)]
    #[pallet::weight(T::WeightInfo::force_resolve_proposal_from_votes(
      T::MaxWinningVoteAccountsPerCall::get()
    ))]
    pub fn force_resolve_proposal_from_votes(
      origin: OriginFor<T>,
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> DispatchResult {
      T::AdminOrigin::ensure_origin(origin)?;
      Self::resolve_active_proposal_from_votes_with_policy(domain, item_id, false)
    }

    #[pallet::call_index(10)]
    #[pallet::weight(T::WeightInfo::unlock_vote_power())]
    #[transactional]
    pub fn unlock_vote_power(origin: OriginFor<T>, lock_id: T::VotePowerLockId) -> DispatchResult {
      let account = ensure_signed(origin)?;
      let position = VotePowerCustodyByAccount::<T>::get(&account, lock_id)
        .ok_or(Error::<T>::VotePowerCustodyNotFound)?;
      ensure!(
        T::EpochProvider::current_epoch() >= position.lock_until,
        Error::<T>::VotePowerCustodyLockActive
      );
      T::VotePowerCustody::unlock(&account, lock_id, position.amount)?;
      VotePowerCustodyByAccount::<T>::remove(&account, lock_id);
      Self::deposit_event(Event::VotePowerCustodyReleased {
        account,
        lock_id,
        amount: position.amount,
      });
      Ok(())
    }
  }

  #[pallet::view_functions]
  impl<T: Config> Pallet<T> {
    pub fn governance_participation_coefficient(
      domain: T::DomainId,
      account: T::AccountId,
    ) -> FixedU128 {
      Self::do_governance_participation_coefficient(domain, &account)
    }

    pub fn govxp_counters(domain: T::DomainId, account: T::AccountId) -> GovXpCounters {
      Self::do_govxp_counters(domain, &account)
    }

    pub fn recent_finalized_proposals(
      domain: T::DomainId,
    ) -> BoundedVec<
      RecentFinalizedProposal<
        T::AccountId,
        T::DomainId,
        T::WinningVoteItemId,
        T::Hash,
        T::Epoch,
        crate::CidBytesOf<T>,
      >,
      T::MaxRecentFinalizedProposalsPerDomain,
    > {
      Self::do_recent_finalized_proposals(domain)
    }

    pub fn governance_domain_policy(domain: T::DomainId) -> crate::GovernanceDomainPolicy {
      T::GovernanceDomainPolicyProvider::policy(domain)
    }

    pub fn proposal_vote_power_profile(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      vote: ProposalVoteKind,
    ) -> Option<crate::ProposalVotePowerProfile> {
      Self::do_proposal_vote_power_profile(domain, item_id, vote)
    }

    pub fn proposal_vote_tally(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<ProposalVoteTally> {
      Self::do_proposal_vote_tally(domain, item_id)
    }

    pub fn account_governance_power_view(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
      account: T::AccountId,
    ) -> Option<AccountGovernancePowerView<T::Epoch>> {
      Self::do_account_governance_power_view(domain, item_id, account)
    }

    pub fn active_proposal_count(domain: T::DomainId) -> u32 {
      ActiveProposalIdsByDomain::<T>::decode_len(domain).unwrap_or(0) as u32
    }

    pub fn proposal_primary_track_tally(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<ProposalPrimaryTrackTally> {
      Self::do_proposal_primary_track_tally(domain, item_id)
    }

    pub fn retained_proposal_winning_primary_option(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<ProposalPrimaryTrackOption> {
      ProposalWinningPrimaryOptionByItem::<T>::get(domain, item_id)
    }

    pub fn proposal_status(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<ProposalStatus<T::Epoch>> {
      Self::do_proposal_status(domain, item_id)
    }

    pub fn proposal_execution_authority(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<ProposalExecutionAuthority> {
      Self::do_proposal_execution_authority(domain, item_id)
    }

    pub fn authorized_runtime_upgrade() -> Option<crate::AuthorizedRuntimeUpgrade<T::Hash>> {
      T::ProposalRuntimeUpgradeAuthorizationProvider::authorized_upgrade()
    }

    pub fn proposal_admission_policy_view(
      domain: T::DomainId,
      payload_kind: ProposalPayloadKind,
    ) -> crate::ProposalAdmissionPolicyView<BalanceOf<T>> {
      Self::proposal_admission_policy(domain, payload_kind)
    }

    pub fn proposal_payload_availability(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<PayloadHashPreimageStatus> {
      Self::do_proposal_payload_availability(domain, item_id)
    }

    pub fn payload_hash_preimage_status(payload_hash: T::Hash) -> PayloadHashPreimageStatus {
      PayloadHashPreimageStatus {
        have_preimage: T::ProposalPayloadPreimageProvider::have_preimage(&payload_hash),
        preimage_requested: T::ProposalPayloadPreimageProvider::preimage_requested(&payload_hash),
        payload_len: T::ProposalPayloadPreimageProvider::preimage_len(&payload_hash),
      }
    }

    pub fn payload_preimage_note_cost(payload_len: u32) -> Option<BalanceOf<T>> {
      T::ProposalPayloadPreimageNoteCostProvider::note_cost(payload_len)
    }

    pub fn proposal_timing(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<ProposalTiming<T::Epoch>> {
      Self::do_proposal_timing(domain, item_id)
    }

    pub fn proposal_primary_track_family(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<crate::ProposalPrimaryTrackFamily> {
      Self::do_proposal_primary_track_family(domain, item_id)
    }

    pub fn proposal_urgent_eligibility(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<bool> {
      Self::do_proposal_urgent_eligibility(domain, item_id)
    }

    pub fn finalized_proposal_outcome(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<FinalizedProposalOutcome<T::Epoch>> {
      FinalizedProposals::<T>::get(domain, item_id).map(|record| record.outcome)
    }

    pub fn proposal_execution_detail(
      domain: T::DomainId,
      item_id: T::WinningVoteItemId,
    ) -> Option<
      crate::ProposalExecutionDetail<T::AccountId, T::DomainId, T::Hash, crate::CidBytesOf<T>>,
    > {
      FinalizedProposals::<T>::get(domain, item_id)?.execution_detail
    }
  }
}
