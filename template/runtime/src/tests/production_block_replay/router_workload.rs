//! Real market construction and authored counterpart to the shared-recipient Transfer profile.
use super::*;
use pallet_deos_actors::{Precondition, Predicate};
use primitives::AssetKind;

pub(super) const FOREIGN: u32 = 0xF000_0001;
pub(super) const WITNESSES: [u32; 2] = [500_001, 500_002];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Workload {
  Transfer,
  RouterFourPredicates,
}

impl Workload {
  pub(super) fn predicates(self) -> u32 {
    if self == Self::Transfer { 0 } else { 4 }
  }

  pub(super) fn steps(self) -> ContractSteps<Runtime> {
    if self == Self::Transfer {
      return actors_integration_tests::transfer_contract_steps(
        super::super::super::common::BOB,
        AssetKind::Native,
        crate::EXISTENTIAL_DEPOSIT,
      );
    }
    let predicates = [
      AssetKind::Native,
      AssetKind::Foreign(FOREIGN),
      AssetKind::Local(WITNESSES[0]),
      AssetKind::Local(WITNESSES[1]),
    ]
    .into_iter()
    .map(|asset| Predicate::BalanceAbove {
      asset,
      threshold: 1,
    })
    .collect::<Vec<_>>();
    vec![StepOf::<Runtime> {
      precondition: Some(Precondition {
        clauses: vec![predicates.try_into().unwrap()].try_into().unwrap(),
      }),
      task: Task::SwapOut {
        asset_in: AssetKind::Foreign(FOREIGN),
        asset_out: AssetKind::Native,
        amount_out: AmountResolution::Fixed(crate::EXISTENTIAL_DEPOSIT),
        input_limit: InputLimit::Absolute(10 * crate::EXISTENTIAL_DEPOSIT),
        slippage_tolerance: Perbill::from_percent(5),
      },
      on_error: StepErrorPolicy::AbortCycle,
    }]
    .try_into()
    .unwrap()
  }
}

// This is the SDK's static public identity, not a role read from the class being tested.
fn fixture_issuer() -> crate::AccountId {
  polkadot_sdk::sp_keyring::Sr25519Keyring::Alice.to_account_id()
}

fn checked_issuer(asset: u32, derived: crate::AccountId) -> crate::AccountId {
  let declared = fixture_issuer();
  let stored = polkadot_sdk::pallet_assets::Asset::<Runtime>::get(asset)
    .unwrap_or_else(|| panic!("missing Router fixture asset {asset}"))
    .issuer;
  assert!(
    derived == declared && stored == declared,
    "Router fixture issuer mismatch: asset={asset} preset={} block={} thread={:?} \
     derivation=sr25519://Alice derived_mismatch={} stored_mismatch={} \
     declared={declared:?} derived={derived:?} stored={stored:?}",
    polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET,
    System::block_number(),
    std::thread::current().name(),
    derived != declared,
    stored != declared,
  );
  declared
}

fn mint(asset: u32, account: &crate::AccountId, amount: u128) {
  let derived = sr25519::Pair::from_string("//Alice", None)
    .unwrap()
    .public();
  let issuer = checked_issuer(asset, derived.into());
  assert_ok!(Assets::mint(
    RuntimeOrigin::signed(issuer),
    asset,
    account.clone().into(),
    amount
  ));
}

#[test]
fn mint_requires_the_declared_fixture_issuer() {
  TestExternalities::new(reference_genesis_storage(&[])).execute_with(|| {
    let issuer = fixture_issuer();
    assert_ne!(
      issuer, ALICE,
      "symbolic beneficiary is not the development signing key"
    );
    for (asset, owner) in [(WITNESSES[0], issuer), (WITNESSES[1], ALICE)] {
      assert_ok!(Assets::force_create(
        RuntimeOrigin::root(),
        asset,
        owner.into(),
        true,
        1
      ));
    }
    mint(WITNESSES[0], &ALICE, 10);
    assert_eq!(Assets::balance(WITNESSES[0], ALICE), 10);
    let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
    // A panic unrelated to the issuer comparison must not satisfy the negative control.
    let refusal = |error: Box<dyn std::any::Any + Send>, asset: u32, flags: &str| {
      let message = error.downcast_ref::<String>().expect("issuer diagnostic");
      assert!(message.contains(&format!("Router fixture issuer mismatch: asset={asset} ")));
      assert!(message.contains(flags), "{message}");
    };
    refusal(
      std::panic::catch_unwind(|| mint(WITNESSES[1], &ALICE, 10)).unwrap_err(),
      WITNESSES[1],
      "derived_mismatch=false stored_mismatch=true",
    );
    // Inject only public account values, including the case where both wrong inputs agree.
    for (asset, flags) in [
      (FOREIGN, "derived_mismatch=true stored_mismatch=false"),
      (WITNESSES[1], "derived_mismatch=true stored_mismatch=true"),
    ] {
      refusal(
        std::panic::catch_unwind(|| checked_issuer(asset, ALICE)).unwrap_err(),
        asset,
        flags,
      );
    }
    assert_eq!(
      polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
      before
    );
    assert_eq!(Assets::balance(WITNESSES[1], ALICE), 0);
  });
}

pub(super) fn prepare_market() {
  let depth = 1_000_000_000_000_000_000_000_000u128;
  add_balance(&ALICE, depth.checked_mul(4).unwrap());
  mint(FOREIGN, &ALICE, depth.checked_mul(2).unwrap());
  for asset in WITNESSES {
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      asset,
      fixture_issuer().into(),
      true,
      1
    ));
  }
  let foreign = AssetKind::Foreign(FOREIGN);
  super::super::super::common::ensure_asset_conversion_pool(AssetKind::Native, foreign);
  assert_ok!(super::super::super::common::add_liquidity(
    RuntimeOrigin::signed(ALICE),
    AssetKind::Native,
    foreign,
    depth,
    depth,
    1,
    1,
    &ALICE
  ));
}

pub(super) fn input_cap() -> u128 {
  crate::EXISTENTIAL_DEPOSIT.checked_mul(10).unwrap()
}

pub(super) fn fund(account: &crate::AccountId, blocks: u32) {
  fund_actions(account, blocks.checked_add(1).unwrap());
}

pub(super) fn fund_actions(account: &crate::AccountId, actions: u32) {
  let foreign = input_cap()
    .checked_mul(u128::from(actions))
    .unwrap()
    .checked_add(10)
    .unwrap();
  mint(FOREIGN, account, foreign);
  for asset in WITNESSES {
    mint(asset, account, 10);
  }
}
