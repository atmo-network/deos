//! Native-only Parent trap/claim controls. No production custody or admission binding.
use super::*;
use crate::{System, tests::common::new_test_ext};
use frame_support::{
  BoundedVec, assert_ok,
  storage::{TransactionOutcome, unhashed, with_transaction},
  traits::{
    Get,
    fungibles::{Inspect, Mutate},
  },
};
use sp_runtime::traits::MaybeEquivalence;
use std::cell::Cell;
use terminal_capacity::{local, ticket_key, unpaid};

// One authority, version and singleton asset set. Equal occurrences can have distinct backing.
const AMOUNT: Balance = 100;
const KEY: &[u8] = b":test:parent-claim:classes";
type Classes = BoundedVec<u32, ConstU32<2>>;

fn classes() -> Classes {
  unhashed::get(KEY).unwrap_or_default()
}

fn count() -> u32 {
  let total = held(&Location::parent(), Location::parent());
  assert_eq!(total % AMOUNT, 0);
  u32::try_from(total / AMOUNT).unwrap()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
  Stock,
  Recover,
  Bound(u32),
}

thread_local! {
  static SCOPE: Cell<Scope> = const { Cell::new(Scope::Stock) };
}

fn scoped<T>(scope: Scope, run: impl FnOnce() -> T) -> T {
  struct Restore(Scope);
  impl Drop for Restore {
    fn drop(&mut self) {
      SCOPE.set(self.0);
    }
  }
  let _restore = Restore(SCOPE.replace(scope));
  run()
}

// Both SDK withdrawal and Actor-aware deposit must resolve the same class. Never rewrite the registry.
pub struct ForeignClassLookup;

impl ForeignClassLookup {
  pub(crate) fn location_to_asset(location: Location) -> Option<u32> {
    match SCOPE.get() {
      Scope::Bound(id) if location == Location::parent() => Some(id),
      _ => AssetRegistry::location_to_asset(location),
    }
  }
}

impl MaybeEquivalence<Location, u32> for ForeignClassLookup {
  fn convert(location: &Location) -> Option<u32> {
    Self::location_to_asset(location.clone())
  }

  fn convert_back(id: &u32) -> Option<Location> {
    AssetRegistry::asset_to_location(id)
  }
}

pub(super) fn active() -> bool {
  SCOPE.get() != Scope::Stock
}

// Only the closed ClaimAsset + DepositAsset program may borrow the head binding.
// Never roll back a message containing independent ingress.
pub(super) fn recover(
  origin: Location,
  amount: Option<Balance>,
  run: impl FnOnce() -> Outcome,
) -> Outcome {
  let refuse = Outcome::Error(InstructionError {
    index: 0,
    error: XcmError::UnknownClaim,
  });
  if SCOPE.get() != Scope::Recover || origin != Location::parent() || amount != Some(AMOUNT) {
    return refuse;
  }
  let mut pending = classes();
  if pending.is_empty() || pending.len() as u32 != count() {
    return refuse;
  }
  let id = pending.remove(0);
  let result: Result<Outcome, DispatchError> = with_transaction(|| {
    let outcome = scoped(Scope::Bound(id), run);
    if !matches!(outcome, Outcome::Complete { .. }) {
      // Includes an SDK re-trap after failed DepositAsset. Keep the original FIFO position.
      if matches!(
        outcome,
        Outcome::Incomplete {
          error: InstructionError { index: 2, .. },
          ..
        }
      ) {
        assert!(System::events().iter().any(|record| matches!(
          &record.event,
          RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsTrapped { hash, .. })
            if *hash == ticket_key(Location::parent(), AMOUNT)
        )));
      }
      assert_eq!(count(), pending.len() as u32 + 1);
      return TransactionOutcome::Rollback(Ok(outcome));
    }
    assert_eq!(count(), pending.len() as u32);
    if pending.is_empty() {
      unhashed::kill(KEY);
    } else {
      unhashed::put(KEY, &pending);
    }
    TransactionOutcome::Commit(Ok(outcome))
  });
  result.unwrap()
}

// This closed reserve/trap fixture cannot change routing between mint and terminal drop.
fn trap(nonce: u8) {
  let id = AssetRegistry::location_to_asset(Location::parent()).unwrap();
  let before = Assets::total_issuance(id);
  let mut pending = classes();
  assert_eq!(pending.len() as u32, count());
  pending.try_push(id).unwrap();
  process_parent(
    Xcm(vec![
      unpaid(),
      ReserveAssetDeposited((Location::parent(), AMOUNT).into()),
      Trap(0),
    ]),
    nonce,
    false,
  );
  assert_eq!(Assets::total_issuance(id), before + AMOUNT);
  assert_eq!(count(), pending.len() as u32);
  unhashed::put(KEY, &pending);
}

fn recovery(destination: Location) -> Xcm<RuntimeCall> {
  Xcm(vec![
    unpaid(),
    ClaimAsset {
      assets: (Location::parent(), AMOUNT).into(),
      ticket: Location::here(),
    },
    DepositAsset {
      assets: AllCounted(1).into(),
      beneficiary: destination,
    },
  ])
}

fn claim(destination: Location, nonce: u8, complete: bool) {
  scoped(Scope::Recover, || {
    process_parent(recovery(destination), nonce, complete);
  });
}

fn assert_refused(origin: Location, program: Xcm<RuntimeCall>) {
  let before = sp_io::storage::root(crate::VERSION.state_version());
  let result = scoped(Scope::Recover, || {
    RuntimeXcmExecutor::prepare_and_execute(origin, program, &mut [3; 32], Weight::MAX, Weight::MAX)
  });
  assert_eq!(
    result,
    Outcome::Error(InstructionError {
      index: 0,
      error: XcmError::UnknownClaim
    })
  );
  assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);
}

fn two_classes() -> [u32; 2] {
  let parent = Location::parent();
  let first = register_relay_asset();
  trap(1);
  let moved = Location::new(1, [Parachain(7001)]);
  assert_ok!(crate::configs::assets_config::fixture_migrate(
    parent.clone(),
    moved.clone()
  ));
  let second = TYPE_FOREIGN | 125;
  assert_ne!(first, second);
  assert_ok!(AssetRegistry::register_foreign_asset_with_id(
    RuntimeOrigin::root(),
    parent.clone(),
    second,
    primitives::assets::CurrencyMetadata {
      name: b"Second".to_vec(),
      symbol: b"TWO".to_vec(),
      decimals: 12,
    },
    1,
    true
  ));
  assert_eq!(AssetRegistry::asset_to_location(first), Some(moved));
  assert_eq!(
    AssetRegistry::location_to_asset(parent.clone()),
    Some(second)
  );
  assert_eq!(
    AssetRegistry::asset_to_location(second),
    Some(parent.clone())
  );
  trap(2);
  assert_eq!(count(), 2);
  let ids = [first, second];
  assert_eq!(ids.map(Assets::total_issuance), [AMOUNT; 2]);
  ids
}

#[test]
fn exact_amount_alone_credits_the_replacement_class() {
  new_test_ext().execute_with(|| {
    let ids = two_classes();
    let who = AccountId::new([77; 32]);
    process_parent(recovery(local(who.clone())), 3, true);
    assert_eq!(ids.map(|id| Assets::balance(id, &who)), [0, AMOUNT]);
    assert_eq!(count(), 1);
    // Never use an unrelated live mapping to guess which occurrence was consumed.
    assert_refused(Location::parent(), recovery(local(who.clone())));
    // The remaining class is still funded but no longer reachable through Parent.
    process_parent(recovery(local(who.clone())), 4, false);
    assert_eq!(count(), 1);
    assert_eq!(ids.map(|id| Assets::balance(id, &who)), [0, AMOUNT]);
    assert_eq!(
      ids.map(|id| Assets::balance(id, crate::configs::fixture_trap_account())),
      [AMOUNT, 0]
    );
    assert_eq!(ids.map(Assets::total_issuance), [AMOUNT; 2]);
  });
}

#[test]
fn equal_parent_tickets_preserve_the_accepted_class() {
  let mut ext = new_test_ext();
  let ids = ext.execute_with(two_classes);
  ext.commit_all().unwrap();
  ext.execute_with(|| {
    let who = AccountId::new([77; 32]);
    let other = AccountId::new([78; 32]);
    let balances = |account: &AccountId| ids.map(|id| Assets::balance(id, account));
    System::reset_events();
    let before = sp_io::storage::root(crate::VERSION.state_version());
    let first = || {
      claim(local(who.clone()), 3, true);
      assert!(System::events().iter().any(|record| matches!(
        record.event,
        RuntimeEvent::Assets(crate::pallet_assets::Event::Withdrawn { asset_id, amount: AMOUNT, ref who })
          if asset_id == ids[0] && who == &crate::configs::fixture_trap_account()
      )));
      assert_eq!(balances(&who), [AMOUNT, 0]);
      assert_eq!(count(), 1);
      assert_eq!(classes().as_slice(), &ids[1..]);
      assert_eq!(ids.map(Assets::total_issuance), [AMOUNT; 2]);
      assert_eq!(
        AssetRegistry::location_to_asset(Location::parent()),
        Some(ids[1])
      );
    };
    let rollback: Result<(), DispatchError> = with_transaction(|| {
      first();
      TransactionOutcome::Rollback(Ok(()))
    });
    rollback.unwrap();
    assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);
    assert_eq!(balances(&who), [0; 2]);
    assert_eq!(classes().as_slice(), ids);
    assert_eq!(count(), 2);

    first();
    claim(local(other.clone()), 4, true);
    assert_eq!(count(), 0);
    assert!(!unhashed::exists(KEY));
    assert_refused(Location::parent(), recovery(local(who.clone())));
    assert_eq!(balances(&other), [0, AMOUNT]);
    assert_eq!(balances(&who), [AMOUNT, 0]);
    assert_eq!(ids.map(Assets::total_issuance), [AMOUNT; 2]);
  });
}

#[test]
fn failed_delivery_and_frozen_backing_keep_the_original_head() {
  new_test_ext().execute_with(|| {
    let ids = two_classes();
    let who = AccountId::new([77; 32]);
    assert_refused(local(who.clone()), recovery(local(who.clone())));
    let mut mixed = recovery(local(who.clone()));
    mixed
      .0
      .push(ReserveAssetDeposited((Location::parent(), AMOUNT).into()));
    assert_refused(Location::parent(), mixed);
    let refuse = |destination| {
      System::reset_events();
      let before = sp_io::storage::root(crate::VERSION.state_version());
      claim(destination, 3, false);
      assert_eq!(sp_io::storage::root(crate::VERSION.state_version()), before);
      assert_eq!(classes().as_slice(), ids);
      assert_eq!(count(), 2);
      assert_eq!(ids.map(|id| Assets::balance(id, &who)), [0; 2]);
    };
    refuse(Location::new(0, [GeneralIndex(7)]));
    let admin =
      || RuntimeOrigin::signed(crate::configs::assets_config::AssetRegistryAccount::get());
    let trap = crate::configs::fixture_trap_account();
    assert_ok!(Assets::freeze(admin(), ids[0], trap.clone().into()));
    refuse(local(who.clone()));
    assert_ok!(Assets::thaw(admin(), ids[0], trap.into()));
    let funding = Balance::MAX - AMOUNT;
    let holder = AccountId::new([79; 32]);
    assert_eq!(Assets::mint_into(ids[0], &holder, funding), Ok(funding));
    claim(local(who.clone()), 4, true);
    assert_eq!(Assets::total_issuance(ids[0]), Balance::MAX);
    assert_eq!(ids.map(|id| Assets::balance(id, &who)), [AMOUNT, 0]);
    assert_eq!(classes().as_slice(), &ids[1..]);
    assert_eq!(count(), 1);
  });
}
