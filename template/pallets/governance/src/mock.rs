use crate as pallet_governance;
use polkadot_sdk::frame_support::{
  construct_runtime, derive_impl, parameter_types, traits::ConstU16, traits::ConstU32,
  traits::ConstU64,
};
use polkadot_sdk::frame_system::{self, EnsureRoot};
use polkadot_sdk::pallet_balances;
use polkadot_sdk::sp_runtime::{
  BuildStorage,
  testing::H256,
  traits::{BlakeTwo256, IdentityLookup},
};
use std::{cell::RefCell, collections::BTreeMap};

pub type AccountId = u64;
pub type DomainId = u32;
pub type Epoch = u64;
type Block = frame_system::mocking::MockBlock<Test>;

construct_runtime!(
  pub struct Test {
    System: frame_system,
    Balances: pallet_balances,
    Governance: pallet_governance,
  }
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
  type Block = Block;
  type AccountId = AccountId;
  type Lookup = IdentityLookup<Self::AccountId>;
  type Hash = H256;
  type Hashing = BlakeTwo256;
  type AccountData = pallet_balances::AccountData<u128>;
}

thread_local! {
  static PROPOSAL_VOTE_WEIGHTS: RefCell<BTreeMap<AccountId, crate::U256>> = RefCell::new(BTreeMap::new());
  static PROPOSAL_VOTE_CONTEXTS: RefCell<Vec<(DomainId, u32, Epoch, Epoch, Epoch, Epoch, AccountId)>> = const { RefCell::new(Vec::new()) };
  static VETO_VOTE_WEIGHTS: RefCell<BTreeMap<AccountId, u64>> = RefCell::new(BTreeMap::new());
  static VETO_TOTAL_ISSUANCE: RefCell<u64> = const { RefCell::new(0) };
  static PAYLOAD_PREIMAGE_STATES: RefCell<BTreeMap<H256, (bool, bool, Option<u32>)>> = RefCell::new(BTreeMap::new());
  static PAYLOAD_COMPATIBILITY_SCHEMA: RefCell<u16> = const { RefCell::new(1) };
  static AUTHORIZED_RUNTIME_UPGRADE: RefCell<Option<pallet_governance::AuthorizedRuntimeUpgrade<H256>>> = const { RefCell::new(None) };
  static PAYLOAD_EXECUTOR_ENABLED: RefCell<bool> = const { RefCell::new(false) };
  static PAYLOAD_EXECUTION_CALLS: RefCell<u32> = const { RefCell::new(0) };
  static PAYLOAD_EXECUTION_RESULTS: RefCell<BTreeMap<H256, bool>> = RefCell::new(BTreeMap::new());
  static PAYLOAD_EXECUTION_REMOVE_FINALIZATION: RefCell<bool> = const { RefCell::new(false) };
}

pub struct MockEpochProvider;
impl pallet_governance::EpochProvider<Epoch> for MockEpochProvider {
  fn current_epoch() -> Epoch {
    System::block_number()
  }
}

pub struct MockProposalVoteWeightProvider;
impl pallet_governance::ProposalVoteWeightProvider<AccountId, DomainId, u32, Epoch>
  for MockProposalVoteWeightProvider
{
  fn vote_weight(
    domain: DomainId,
    context: &pallet_governance::ProposalVoteContext<u32, Epoch>,
    account: &AccountId,
  ) -> crate::U256 {
    PROPOSAL_VOTE_CONTEXTS.with(|contexts| {
      contexts.borrow_mut().push((
        domain,
        context.item_id,
        context.current_epoch,
        context.submitted_epoch,
        context.maturity_epoch,
        context.vote_epoch,
        *account,
      ));
    });
    PROPOSAL_VOTE_WEIGHTS.with(|weights| {
      weights
        .borrow()
        .get(account)
        .copied()
        .unwrap_or_else(crate::U256::one)
    })
  }
}

pub struct MockGovernanceDomainPolicyProvider;
impl pallet_governance::GovernanceDomainPolicyProvider<DomainId>
  for MockGovernanceDomainPolicyProvider
{
  fn policy(_domain: DomainId) -> pallet_governance::GovernanceDomainPolicy {
    pallet_governance::GovernanceDomainPolicy {
      ordinary_power_profile: pallet_governance::ProposalVotePowerProfile::DecliningDirectStake,
      protection_power_profile: pallet_governance::ProposalVotePowerProfile::DecliningVetoAsset,
    }
  }
}

pub struct MockProposalTrackPowerProfileProvider;
impl pallet_governance::ProposalTrackPowerProfileProvider<DomainId, u32>
  for MockProposalTrackPowerProfileProvider
{
  fn power_profile(
    domain: DomainId,
    _item_id: u32,
    track: pallet_governance::ProposalTrackFamily,
  ) -> pallet_governance::ProposalVotePowerProfile {
    let policy =
      <MockGovernanceDomainPolicyProvider as pallet_governance::GovernanceDomainPolicyProvider<
        DomainId,
      >>::policy(domain);
    match track {
      pallet_governance::ProposalTrackFamily::Ordinary => policy.ordinary_power_profile,
      pallet_governance::ProposalTrackFamily::Veto => policy.protection_power_profile,
    }
  }
}

pub struct MockProposalPrimaryTrackFamilyProvider;
impl pallet_governance::ProposalPrimaryTrackFamilyProvider<DomainId>
  for MockProposalPrimaryTrackFamilyProvider
{
  fn family(
    domain: DomainId,
    payload_kind: pallet_governance::ProposalPayloadKind,
  ) -> pallet_governance::ProposalPrimaryTrackFamily {
    if domain == 43 && payload_kind == pallet_governance::ProposalPayloadKind::L2TreasurySpend {
      return pallet_governance::ProposalPrimaryTrackFamily::Invoice;
    }
    pallet_governance::ProposalPrimaryTrackFamily::Binary
  }
}

pub struct MockProposalUrgentPolicyProvider;
impl pallet_governance::ProposalUrgentPolicyProvider<DomainId>
  for MockProposalUrgentPolicyProvider
{
  fn is_expeditable(
    domain: DomainId,
    payload_kind: pallet_governance::ProposalPayloadKind,
  ) -> bool {
    domain == 42 && payload_kind == pallet_governance::ProposalPayloadKind::L1RootAction
  }

  fn executes_immediately_on_unanimous_pass(
    domain: DomainId,
    payload_kind: pallet_governance::ProposalPayloadKind,
  ) -> bool {
    domain == 42 && payload_kind == pallet_governance::ProposalPayloadKind::L1RootAction
  }

  fn requires_exact_unanimity(
    domain: DomainId,
    payload_kind: pallet_governance::ProposalPayloadKind,
  ) -> bool {
    MockExactUnanimity::get() && Self::is_expeditable(domain, payload_kind)
  }
}

pub struct MockProposalSubmissionAuthorityProvider;
impl pallet_governance::ProposalSubmissionAuthorityProvider<DomainId>
  for MockProposalSubmissionAuthorityProvider
{
  fn authority(
    domain: DomainId,
    payload_kind: pallet_governance::ProposalPayloadKind,
  ) -> pallet_governance::ProposalSubmissionAuthority {
    if domain == 42
      && matches!(
        payload_kind,
        pallet_governance::ProposalPayloadKind::L1RootAction
          | pallet_governance::ProposalPayloadKind::Intent
      )
    {
      return pallet_governance::ProposalSubmissionAuthority::PrimaryEligibleSigned;
    }
    if domain == 44 && payload_kind == pallet_governance::ProposalPayloadKind::Intent {
      return pallet_governance::ProposalSubmissionAuthority::Signed;
    }
    if domain == 43 && payload_kind == pallet_governance::ProposalPayloadKind::L2SignalToL1 {
      return pallet_governance::ProposalSubmissionAuthority::Signed;
    }
    pallet_governance::ProposalSubmissionAuthority::AdminOnly
  }
}

pub struct MockProposalSubmissionEligibilityProvider;
impl pallet_governance::ProposalSubmissionEligibilityProvider<AccountId, DomainId>
  for MockProposalSubmissionEligibilityProvider
{
  fn has_primary_governance_power(domain: DomainId, account: &AccountId) -> bool {
    domain == 42
      && PROPOSAL_VOTE_WEIGHTS.with(|weights| {
        weights.borrow().get(account).copied().unwrap_or_default() > crate::U256::zero()
      })
  }
}

#[cfg(feature = "runtime-benchmarks")]
pub struct MockGovernanceBenchmarkHelper;

#[cfg(feature = "runtime-benchmarks")]
impl
  pallet_governance::BenchmarkHelper<
    AccountId,
    DomainId,
    H256,
    DomainId,
    u128,
    crate::CidBytesOf<Test>,
  > for MockGovernanceBenchmarkHelper
{
  fn prepare_maximum_finalized_execution(
    account: &AccountId,
  ) -> Result<
    (
      DomainId,
      pallet_governance::ProposalPayloadKind,
      H256,
      pallet_governance::ProposalExecutionSuccessDetail<
        AccountId,
        DomainId,
        H256,
        crate::CidBytesOf<Test>,
      >,
    ),
    polkadot_sdk::sp_runtime::DispatchError,
  > {
    use polkadot_sdk::sp_runtime::traits::Hash as _;
    let invoice_cid: crate::CidBytesOf<Test> = b"bafkqanyha4dqobyha4dqobyha4dqobyha4dqobyha4dqobyha4dqobyha4dqobyha4dqobyha4dqobyha4dqobyha4dqoby".to_vec().try_into().unwrap();
    let payload = codec::Encode::encode(&(invoice_cid.clone(), 99u64, *account, 42u32, 100u128));
    Ok((
      42,
      pallet_governance::ProposalPayloadKind::L2TreasurySpend,
      BlakeTwo256::hash(&payload),
      pallet_governance::ProposalExecutionSuccessDetail::TreasurySpendExecuted {
        invoice_cid,
        treasury_account: 99,
        beneficiary: *account,
        payout_asset: 42,
        base_amount: 100,
        scalar: pallet_governance::ProposalTreasurySpendScalar::Amplify,
        target_amount: 200,
        actual_amount: 150,
        capacity_limited: true,
        settlement_kind:
          pallet_governance::ProposalTreasurySpendSettlementKind::InvoiceScalarTransfer,
      },
    ))
  }

  fn prepare_primary_eligible_submitter(
    account: &AccountId,
  ) -> Result<(DomainId, H256, Vec<u8>), polkadot_sdk::sp_runtime::DispatchError> {
    use polkadot_sdk::sp_runtime::traits::Hash as _;
    PROPOSAL_VOTE_WEIGHTS.with(|weights| {
      weights.borrow_mut().insert(*account, crate::U256::one());
    });
    let payload = vec![0u8; 32];
    let payload_hash = BlakeTwo256::hash(&payload);
    set_payload_preimage_state_with_len(payload_hash, true, false, Some(payload.len() as u32));
    let _ =
      <Balances as polkadot_sdk::frame_support::traits::Currency<AccountId>>::deposit_creating(
        account, 100,
      );
    Ok((42, payload_hash, payload))
  }

  fn prepare_maximum_payload_witness(
    account: &AccountId,
  ) -> Result<
    (
      DomainId,
      pallet_governance::ProposalPayloadKind,
      H256,
      Vec<u8>,
    ),
    polkadot_sdk::sp_runtime::DispatchError,
  > {
    use polkadot_sdk::sp_runtime::traits::Hash as _;
    let payload = vec![0u8; 256];
    let required = <Test as pallet_governance::Config>::PayloadAdmissionWitnessDeposit::get()
      + <Balances as polkadot_sdk::frame_support::traits::Currency<AccountId>>::minimum_balance();
    let _ =
      <Balances as polkadot_sdk::frame_support::traits::Currency<AccountId>>::deposit_creating(
        account, required,
      );
    let payload_hash = BlakeTwo256::hash(&payload);
    set_payload_preimage_state_with_len(payload_hash, true, false, Some(payload.len() as u32));
    Ok((
      44,
      pallet_governance::ProposalPayloadKind::Intent,
      payload_hash,
      payload,
    ))
  }

  fn prepare_pending_enactment(
    account: &AccountId,
  ) -> Result<
    (DomainId, pallet_governance::ProposalPayloadKind, H256),
    polkadot_sdk::sp_runtime::DispatchError,
  > {
    let (domain, hash, _) = Self::prepare_primary_eligible_submitter(account)?;
    set_payload_executor_enabled(true);
    Ok((
      domain,
      pallet_governance::ProposalPayloadKind::L1RootAction,
      hash,
    ))
  }

  fn prepare_invoice_voter(
    account: &AccountId,
  ) -> Result<DomainId, polkadot_sdk::sp_runtime::DispatchError> {
    let domain = 43;
    assert_eq!(
      <MockProposalPrimaryTrackFamilyProvider as pallet_governance::ProposalPrimaryTrackFamilyProvider<DomainId>>::family(
        domain,
        pallet_governance::ProposalPayloadKind::L2TreasurySpend,
      ),
      pallet_governance::ProposalPrimaryTrackFamily::Invoice,
    );
    set_vote_weight(
      *account,
      crate::U256::from(u128::MAX) * crate::U256::from(7),
    );
    set_veto_vote_weight(*account, 100);
    set_veto_total_issuance(100);
    Ok(domain)
  }

  fn prepare_protection_voter(
    account: &AccountId,
  ) -> Result<DomainId, polkadot_sdk::sp_runtime::DispatchError> {
    set_veto_vote_weight(*account, 100);
    set_veto_total_issuance(100);
    Ok(42)
  }

  fn prepare_vote_power_custody(
    _account: &AccountId,
  ) -> Result<(DomainId, u128), polkadot_sdk::sp_runtime::DispatchError> {
    use polkadot_sdk::frame_support::traits::Currency;
    // One transferable unit plus the custody account's KeepAlive floor.
    drop(Balances::deposit_creating(
      &PROTECTION_CUSTODY_ACCOUNT,
      ExistentialDeposit::get() + 1,
    ));
    Ok((42, 1))
  }
}

pub struct MockProposalRuntimeUpgradeAuthorizationProvider;
impl pallet_governance::ProposalRuntimeUpgradeAuthorizationProvider<H256>
  for MockProposalRuntimeUpgradeAuthorizationProvider
{
  fn authorized_upgrade() -> Option<pallet_governance::AuthorizedRuntimeUpgrade<H256>> {
    AUTHORIZED_RUNTIME_UPGRADE.with(|authorization| authorization.borrow().clone())
  }
}

pub struct MockProposalPayloadPreimageNoteCostProvider;
impl pallet_governance::ProposalPayloadPreimageNoteCostProvider<u128>
  for MockProposalPayloadPreimageNoteCostProvider
{
  fn note_cost(payload_len: u32) -> Option<u128> {
    Some(2 + u128::from(payload_len))
  }
}

pub struct MockVetoVotePowerProvider;
impl pallet_governance::VetoVotePowerProvider<AccountId, DomainId, u32, Epoch>
  for MockVetoVotePowerProvider
{
  fn vote_weight(
    _domain: DomainId,
    _context: &pallet_governance::ProposalVoteContext<u32, Epoch>,
    account: &AccountId,
  ) -> u64 {
    VETO_VOTE_WEIGHTS.with(|weights| *weights.borrow().get(account).unwrap_or(&0))
  }

  fn raw_vote_weight(_domain: DomainId, account: &AccountId) -> u64 {
    VETO_VOTE_WEIGHTS.with(|weights| *weights.borrow().get(account).unwrap_or(&0))
  }

  fn total_issuance(_domain: DomainId) -> u64 {
    VETO_TOTAL_ISSUANCE.with(|total| *total.borrow())
  }

  fn exact_total_issuance(domain: DomainId) -> Option<crate::U256> {
    (domain == 42)
      .then(MockExactSupply::get)
      .flatten()
      .map(crate::U256::from)
  }
}

pub struct MockProposalPayloadPreimageProvider;
impl pallet_governance::ProposalPayloadPreimageProvider<H256, DomainId>
  for MockProposalPayloadPreimageProvider
{
  fn have_preimage(hash: &H256) -> bool {
    PAYLOAD_PREIMAGE_STATES.with(|states| {
      states
        .borrow()
        .get(hash)
        .map(|state| state.0)
        .unwrap_or(false)
    })
  }

  fn preimage_requested(hash: &H256) -> bool {
    PAYLOAD_PREIMAGE_STATES.with(|states| {
      states
        .borrow()
        .get(hash)
        .map(|state| state.1)
        .unwrap_or(false)
    })
  }

  fn preimage_len(hash: &H256) -> Option<u32> {
    PAYLOAD_PREIMAGE_STATES.with(|states| states.borrow().get(hash).and_then(|state| state.2))
  }

  fn validate_for_witness(
    _domain: DomainId,
    payload_kind: pallet_governance::ProposalPayloadKind,
    _hash: &H256,
    payload: &[u8],
  ) -> Result<
    pallet_governance::ValidatedProposalPayload,
    pallet_governance::ProposalPreimageAdmissionError,
  > {
    let length = u32::try_from(payload.len())
      .map_err(|_| pallet_governance::ProposalPreimageAdmissionError::Oversized)?;
    if length > 256 {
      return Err(pallet_governance::ProposalPreimageAdmissionError::Oversized);
    }
    Ok(pallet_governance::ValidatedProposalPayload {
      payload_len: length,
      execution_authority: mock_payload_execution_authority(payload_kind),
      compatibility: mock_payload_compatibility(),
    })
  }

  fn current_compatibility(
    _domain: DomainId,
    payload_kind: pallet_governance::ProposalPayloadKind,
  ) -> Result<
    (
      pallet_governance::ProposalExecutionAuthority,
      pallet_governance::ProposalPayloadCompatibility,
    ),
    pallet_governance::ProposalPreimageAdmissionError,
  > {
    Ok((
      mock_payload_execution_authority(payload_kind),
      mock_payload_compatibility(),
    ))
  }

  fn payload_length_ceiling(
    _domain: DomainId,
    _payload_kind: pallet_governance::ProposalPayloadKind,
  ) -> Result<u32, pallet_governance::ProposalPreimageAdmissionError> {
    Ok(256)
  }
}

fn mock_payload_execution_authority(
  payload_kind: pallet_governance::ProposalPayloadKind,
) -> pallet_governance::ProposalExecutionAuthority {
  use pallet_governance::{ProposalExecutionAuthority as Authority, ProposalPayloadKind as Kind};
  match payload_kind {
    Kind::L1RootAction => Authority::Root,
    Kind::L2TreasurySpend => Authority::DomainTreasury,
    Kind::L2ParameterChange => Authority::DomainParameters,
    Kind::Intent | Kind::L2SignalToL1 => Authority::NonExecutable,
  }
}

fn mock_payload_compatibility() -> pallet_governance::ProposalPayloadCompatibility {
  pallet_governance::ProposalPayloadCompatibility {
    schema_version: PAYLOAD_COMPATIBILITY_SCHEMA.with(|schema| *schema.borrow()),
    runtime_spec_version: None,
  }
}

pub struct MockProposalPayloadExecutor;
impl
  pallet_governance::ProposalPayloadExecutor<
    AccountId,
    DomainId,
    u32,
    H256,
    crate::CidBytesOf<Test>,
  > for MockProposalPayloadExecutor
{
  fn can_execute(payload_kind: pallet_governance::ProposalPayloadKind) -> bool {
    PAYLOAD_EXECUTOR_ENABLED.with(|enabled| {
      *enabled.borrow() && payload_kind == pallet_governance::ProposalPayloadKind::L1RootAction
    })
  }

  fn execute(
    domain: DomainId,
    item_id: u32,
    _payload_kind: pallet_governance::ProposalPayloadKind,
    payload_hash: H256,
  ) -> Result<
    pallet_governance::ProposalExecutionReceipt<AccountId, DomainId, H256, crate::CidBytesOf<Test>>,
    pallet_governance::ProposalExecutionFailureReason,
  > {
    PAYLOAD_EXECUTION_CALLS.with(|calls| *calls.borrow_mut() += 1);
    polkadot_sdk::frame_support::storage::unhashed::put(
      b"mock-governance-payload-effect",
      &payload_hash,
    );
    let success = PAYLOAD_EXECUTION_RESULTS
      .with(|results| results.borrow().get(&payload_hash).copied().unwrap_or(true));
    if success {
      if PAYLOAD_EXECUTION_REMOVE_FINALIZATION.with(|fault| *fault.borrow()) {
        crate::FinalizedProposals::<Test>::remove(domain, item_id);
      }
      Ok(pallet_governance::ProposalExecutionReceipt::Generic)
    } else {
      Err(pallet_governance::ProposalExecutionFailureReason::DispatchFailed)
    }
  }
}

parameter_types! {
  pub const ExistentialDeposit: u128 = 1;
  pub const ProposalOpeningFee: u128 = 10;
  pub const PayloadAdmissionWitnessDeposit: u128 = 1;
  pub const ProposalFeeRecipient: AccountId = 99;
  pub ProposalApprovalThreshold: polkadot_sdk::sp_runtime::Perbill =
    polkadot_sdk::sp_runtime::Perbill::from_percent(60);
  pub ProposalFastTrackPassThreshold: polkadot_sdk::sp_runtime::Perbill =
    polkadot_sdk::sp_runtime::Perbill::from_percent(50);
  pub ProposalVetoThreshold: polkadot_sdk::sp_runtime::Perbill =
    polkadot_sdk::sp_runtime::Perbill::from_percent(50);
  pub ProposalVetoMinimumVetoTurnout: polkadot_sdk::sp_runtime::Perbill =
    polkadot_sdk::sp_runtime::Perbill::from_percent(1);
  pub static MaxEpochCatchUpPerBlock: u32 = 1;
  pub static ProposalLeadInPeriod: Epoch = 0;
  pub static ProposalProtectionPeriod: Epoch = 2;
  pub static ProposalUrgentVotingPeriod: Epoch = 1;
  pub static ProposalEnactmentDelay: Epoch = 0;
  pub static MockProtectionCustody: bool = false;
  pub static MockProtectionTarget: u128 = 1;
  pub static MockExactUnanimity: bool = false;
  pub static MockExactSupply: Option<u128> = None;
  pub static MockExactBackingAvailable: bool = true;
}

pub const PROTECTION_CUSTODY_ACCOUNT: AccountId = 129;

pub struct MockVotePowerCustody;
impl crate::VotePowerCustody<AccountId, DomainId, DomainId, u128> for MockVotePowerCustody {
  fn lock_id(domain: DomainId, track: crate::ProposalTrackFamily) -> Option<DomainId> {
    (MockProtectionCustody::get() && domain == 42 && track == crate::ProposalTrackFamily::Veto)
      .then_some(domain)
  }

  fn target_amount(
    _domain: DomainId,
    _track: crate::ProposalTrackFamily,
    _account: &AccountId,
    _current_locked: u128,
  ) -> Result<u128, polkadot_sdk::sp_runtime::DispatchError> {
    Ok(MockProtectionTarget::get())
  }

  fn lock(
    account: &AccountId,
    _lock_id: DomainId,
    amount: u128,
  ) -> polkadot_sdk::sp_runtime::DispatchResult {
    use polkadot_sdk::frame_support::traits::{Currency, ExistenceRequirement};
    <Balances as Currency<AccountId>>::transfer(
      account,
      &PROTECTION_CUSTODY_ACCOUNT,
      amount,
      ExistenceRequirement::KeepAlive,
    )
  }

  fn unlock(
    account: &AccountId,
    _lock_id: DomainId,
    amount: u128,
  ) -> polkadot_sdk::sp_runtime::DispatchResult {
    use polkadot_sdk::frame_support::traits::{Currency, ExistenceRequirement};
    <Balances as Currency<AccountId>>::transfer(
      &PROTECTION_CUSTODY_ACCOUNT,
      account,
      amount,
      ExistenceRequirement::KeepAlive,
    )
  }

  fn custodied_amount(_lock_id: DomainId) -> Option<u128> {
    Some(Balances::free_balance(PROTECTION_CUSTODY_ACCOUNT).saturating_sub(1))
  }

  fn exact_protection_backing(
    domain: DomainId,
    lock_id: DomainId,
    amount: u128,
  ) -> Option<crate::U256> {
    (domain == 42 && lock_id == 42 && MockExactBackingAvailable::get())
      .then(|| crate::U256::from(amount))
  }
}

impl pallet_balances::Config for Test {
  type Balance = u128;
  type RuntimeEvent = RuntimeEvent;
  type DustRemoval = ();
  type ExistentialDeposit = ExistentialDeposit;
  type AccountStore = System;
  type WeightInfo = ();
  type MaxLocks = ConstU32<0>;
  type MaxReserves = ConstU32<0>;
  type ReserveIdentifier = [u8; 8];
  type RuntimeHoldReason = ();
  type RuntimeFreezeReason = ();
  type DoneSlashHandler = ();
}

impl pallet_governance::Config for Test {
  type MaxCidBytes = ConstU32<96>;
  type AdminOrigin = EnsureRoot<AccountId>;
  type Currency = Balances;
  type ProposalOpeningFee = ProposalOpeningFee;
  type PayloadAdmissionWitnessDeposit = PayloadAdmissionWitnessDeposit;
  type ProposalFeeRecipient = ProposalFeeRecipient;
  type DomainId = DomainId;
  type VotePowerLockId = DomainId;
  type VotePowerCustody = MockVotePowerCustody;
  type WinningVoteItemId = u32;
  type Epoch = Epoch;
  type EpochProvider = MockEpochProvider;
  type MaxEpochCatchUpPerBlock = MaxEpochCatchUpPerBlock;
  type MaxMaturingProposalsPerBlock = ConstU32<3>;
  type MaxPendingEnactmentsPerBlock = ConstU32<4>;
  type MaxFinalizedProposalOutcomesPerBlock = ConstU32<1024>;
  type MaxExpiringAccountsPerBlock = ConstU32<512>;
  type WinningVoteLookbackEpochs = ConstU32<3>;
  type MaxWinningVotesPerEpoch = ConstU16<2>;
  type MaxWinningVoteItemsPerEpoch = ConstU32<2>;
  type MaxWinningVoteResolutionItemsPerEpoch = ConstU32<16>;
  type MaxWinningVoteAccountsPerCall = ConstU32<256>;
  type MaxProposalPayloadBytes = ConstU32<262>;
  type MaxActiveProposalsPerDomain = ConstU32<16>;
  type StrategicProposalReserve = ConstU32<1>;
  type MaxActiveProposalsPerAuthor = ConstU32<8>;
  type MaxMaturingProposalsPerEpoch = ConstU32<4>;
  type MaxMaturityReservationWindow = ConstU32<4>;
  type MaxPendingEnactments = ConstU32<8>;
  type ProposalVotingPeriod = ConstU64<2>;
  type ProposalLeadInPeriod = ProposalLeadInPeriod;
  type ProposalProtectionPeriod = ProposalProtectionPeriod;
  type ProposalUrgentVotingPeriod = ProposalUrgentVotingPeriod;
  type ProposalEnactmentDelay = ProposalEnactmentDelay;
  type ProposalFastTrackPassThreshold = ProposalFastTrackPassThreshold;
  type ProposalApprovalThreshold = ProposalApprovalThreshold;
  type ProposalVetoThreshold = ProposalVetoThreshold;
  type ProposalVetoMinimumVetoTurnout = ProposalVetoMinimumVetoTurnout;
  type ProposalMinimumTurnout = ConstU64<2>;
  type ProposalConfirmPeriod = ConstU64<0>;
  type FinalizedProposalOutcomeRetentionEpochs = ConstU32<3>;
  type MaxFinalizedProposalOutcomesPerEpoch = ConstU32<1024>;
  type MaxRecentFinalizedProposalsPerDomain = ConstU32<3072>;
  type MaxExpiringAccountsPerEpoch = ConstU32<1024>;
  type ProposalVoteWeightProvider = MockProposalVoteWeightProvider;
  type GovernanceDomainPolicyProvider = MockGovernanceDomainPolicyProvider;
  type ProposalTrackPowerProfileProvider = MockProposalTrackPowerProfileProvider;
  type ProposalPrimaryTrackFamilyProvider = MockProposalPrimaryTrackFamilyProvider;
  type ProposalUrgentPolicyProvider = MockProposalUrgentPolicyProvider;
  type ProposalSubmissionAuthorityProvider = MockProposalSubmissionAuthorityProvider;
  type ProposalSubmissionEligibilityProvider = MockProposalSubmissionEligibilityProvider;
  type ProposalRuntimeUpgradeAuthorizationProvider =
    MockProposalRuntimeUpgradeAuthorizationProvider;
  type ProposalPayloadPreimageNoteCostProvider = MockProposalPayloadPreimageNoteCostProvider;
  type VetoVotePowerProvider = MockVetoVotePowerProvider;
  type ProposalPayloadPreimageProvider = MockProposalPayloadPreimageProvider;
  type ProposalPayloadExecutor = MockProposalPayloadExecutor;
  #[cfg(feature = "runtime-benchmarks")]
  type BenchmarkHelper = MockGovernanceBenchmarkHelper;
  type WeightInfo = ();
}

pub fn set_vote_weight(account: AccountId, weight: impl Into<crate::U256>) {
  PROPOSAL_VOTE_WEIGHTS.with(|weights| {
    weights.borrow_mut().insert(account, weight.into());
  });
}

pub fn take_vote_weight_contexts() -> Vec<(DomainId, u32, Epoch, Epoch, Epoch, Epoch, AccountId)> {
  PROPOSAL_VOTE_CONTEXTS.with(|contexts| std::mem::take(&mut *contexts.borrow_mut()))
}

pub fn set_veto_vote_weight(account: AccountId, weight: u64) {
  VETO_VOTE_WEIGHTS.with(|weights| {
    weights.borrow_mut().insert(account, weight);
  });
}

pub fn set_veto_total_issuance(total_issuance: u64) {
  VETO_TOTAL_ISSUANCE.with(|total| {
    *total.borrow_mut() = total_issuance;
  });
}

pub fn set_authorized_runtime_upgrade(
  authorization: Option<pallet_governance::AuthorizedRuntimeUpgrade<H256>>,
) {
  AUTHORIZED_RUNTIME_UPGRADE.with(|value| *value.borrow_mut() = authorization);
}

pub fn set_payload_preimage_state(hash: H256, have_preimage: bool, preimage_requested: bool) {
  set_payload_preimage_state_with_len(
    hash,
    have_preimage,
    preimage_requested,
    have_preimage.then_some(32),
  );
}

pub fn set_payload_preimage_state_with_len(
  hash: H256,
  have_preimage: bool,
  preimage_requested: bool,
  payload_len: Option<u32>,
) {
  PAYLOAD_PREIMAGE_STATES.with(|states| {
    states
      .borrow_mut()
      .insert(hash, (have_preimage, preimage_requested, payload_len));
  });
}

pub fn set_payload_compatibility_schema(schema_version: u16) {
  PAYLOAD_COMPATIBILITY_SCHEMA.with(|schema| *schema.borrow_mut() = schema_version);
}

pub fn set_payload_executor_enabled(enabled: bool) {
  PAYLOAD_EXECUTOR_ENABLED.with(|value| *value.borrow_mut() = enabled);
}

pub fn payload_execution_calls() -> u32 {
  PAYLOAD_EXECUTION_CALLS.with(|calls| *calls.borrow())
}

pub fn set_payload_execution_remove_finalization(enabled: bool) {
  PAYLOAD_EXECUTION_REMOVE_FINALIZATION.with(|fault| *fault.borrow_mut() = enabled);
}

pub fn set_payload_execution_result(hash: H256, success: bool) {
  PAYLOAD_EXECUTION_RESULTS.with(|results| {
    results.borrow_mut().insert(hash, success);
  });
}

pub fn new_test_ext() -> polkadot_sdk::sp_io::TestExternalities {
  let mut storage = frame_system::GenesisConfig::<Test>::default()
    .build_storage()
    .unwrap();
  pallet_balances::GenesisConfig::<Test> {
    balances: (1u64..=128u64)
      .map(|account| (account, 1_000u128))
      .collect(),
    dev_accounts: None,
  }
  .assimilate_storage(&mut storage)
  .unwrap();
  pallet_governance::GenesisConfig::<Test>::default()
    .assimilate_storage(&mut storage)
    .unwrap();
  let mut ext: polkadot_sdk::sp_io::TestExternalities = storage.into();
  ext.execute_with(|| {
    PROPOSAL_VOTE_WEIGHTS.with(|weights| weights.borrow_mut().clear());
    PROPOSAL_VOTE_CONTEXTS.with(|contexts| contexts.borrow_mut().clear());
    VETO_VOTE_WEIGHTS.with(|weights| weights.borrow_mut().clear());
    VETO_TOTAL_ISSUANCE.with(|total| *total.borrow_mut() = 0);
    PAYLOAD_PREIMAGE_STATES.with(|states| states.borrow_mut().clear());
    PAYLOAD_COMPATIBILITY_SCHEMA.with(|schema| *schema.borrow_mut() = 1);
    AUTHORIZED_RUNTIME_UPGRADE.with(|authorization| authorization.borrow_mut().take());
    PAYLOAD_EXECUTOR_ENABLED.with(|enabled| *enabled.borrow_mut() = false);
    PAYLOAD_EXECUTION_CALLS.with(|calls| *calls.borrow_mut() = 0);
    PAYLOAD_EXECUTION_RESULTS.with(|results| results.borrow_mut().clear());
    PAYLOAD_EXECUTION_REMOVE_FINALIZATION.with(|fault| *fault.borrow_mut() = false);
    MaxEpochCatchUpPerBlock::set(1);
    ProposalLeadInPeriod::set(0);
    ProposalProtectionPeriod::set(2);
    ProposalUrgentVotingPeriod::set(1);
    ProposalEnactmentDelay::set(0);
    MockProtectionCustody::set(false);
    MockProtectionTarget::set(1);
    MockExactUnanimity::set(false);
    MockExactSupply::set(None);
    MockExactBackingAvailable::set(true);
    System::set_block_number(1);
  });
  ext
}
