//! Raw whole-processor diagnostics. The benchmarking MessageQueue uses a no-op processor.
use super::{MessageQueueServiceWeight, RuntimeXcmProcessor, xcm_config::LocationToAccountId};
use crate::{
  AccountId, AssetRegistry, Assets, Balances, PolkadotXcm, Runtime, RuntimeCall, RuntimeOrigin,
};
use alloc::{vec, vec::Vec};
use codec::Encode;
use polkadot_sdk::{
  cumulus_primitives_core::AggregateMessageOrigin,
  frame_benchmarking::{BenchmarkError, v2::*},
  frame_support::{traits::ProcessMessage, weights::WeightMeter},
  frame_system,
  staging_xcm::{VersionedXcm, latest::prelude::*},
  staging_xcm_executor::traits::ConvertLocation,
};

pub struct Pallet<T: Config>(core::marker::PhantomData<T>);
pub trait Config: frame_system::Config {}
impl Config for Runtime {}

type ParentClass =
  polkadot_sdk::pallet_assets::AssetDetails<crate::Balance, AccountId, crate::Balance>;

// Bind the input before creating an Actor, varying the minimum or funding the split.
fn preset_parent() -> Result<(u32, ParentClass), BenchmarkError> {
  use super::{assets_config::AssetRegistryAccount, xcm_config::LocationToAssetId};
  use polkadot_sdk::{
    frame_support::traits::Get, pallet_assets::AssetStatus, sp_runtime::traits::Convert,
  };
  let parent = Location::parent();
  let asset = LocationToAssetId::convert(parent.clone());
  if AssetRegistry::location_to_asset(parent.clone()) != Some(asset)
    || AssetRegistry::asset_to_location(asset) != Some(parent)
  {
    return Err(BenchmarkError::Stop("invalid preset Parent mapping"));
  }
  let class = polkadot_sdk::pallet_assets::Asset::<Runtime>::get(asset)
    .ok_or(BenchmarkError::Stop("missing preset Parent class"))?;
  let owner = AssetRegistryAccount::get();
  if class.status != AssetStatus::Live
    || !class.is_sufficient
    || class.min_balance != 1
    || class.supply != 0
    || class.accounts != 0
    || class.sufficients != 0
    || class.approvals != 0
    || [&class.owner, &class.issuer, &class.admin, &class.freezer]
      .into_iter()
      .any(|role| role != &owner)
  {
    return Err(BenchmarkError::Stop("invalid preset Parent class"));
  }
  Ok((asset, class))
}

struct Fixture {
  body: Vec<u8>,
  recipient: AccountId,
  asset: u32,
  initial_trap_balance: u128,
  initial_recipient_balance: u128,
  meter: WeightMeter,
}

impl Fixture {
  fn prepare(minimum: u128, recipient: Option<AccountId>) -> Result<Self, BenchmarkError> {
    let (asset, mut class) = preset_parent()?;
    crate::System::set_block_number(1);
    let parent = Location::parent();
    // Vary only the fresh-account threshold, outside the measured processor.
    class.min_balance = minimum;
    polkadot_sdk::pallet_assets::Asset::<Runtime>::insert(asset, class);
    let sovereign = LocationToAccountId::convert_location(&parent)
      .ok_or(BenchmarkError::Stop("missing Parent sovereign"))?;
    let ed = crate::EXISTENTIAL_DEPOSIT;
    Balances::force_set_balance(RuntimeOrigin::root(), sovereign.into(), 2 * ed)?;
    let actor_recipient = recipient.is_some();
    let recipient = recipient.unwrap_or_else(|| AccountId::new([76; 32]));
    if !actor_recipient {
      assert!(!crate::System::account_exists(&recipient));
    }
    let initial_recipient_balance = Balances::free_balance(&recipient);
    let native: Asset = (Here, ed).into();
    let foreign: Asset = (parent.clone(), 100u128).into();
    // Keep the trap account live in both cases. Only the fresh beneficiary
    // should exercise the class minimum during the measured refusal.
    let trap = PolkadotXcm::trap_account().ok_or(BenchmarkError::Stop("missing trap account"))?;
    let initial_trap_balance =
      <Assets as polkadot_sdk::frame_support::traits::fungibles::Mutate<_>>::mint_into(
        asset, &trap, minimum,
      )?;
    for location in [Location::here(), parent.clone()] {
      assert_eq!(PolkadotXcm::held_asset_trap(&parent, &AssetId(location)), 0);
    }
    crate::System::reset_events();
    let cap = MessageQueueServiceWeight::get();
    let body = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
      UnpaidExecution {
        weight_limit: Limited(cap),
        check_origin: Some(parent),
      },
      WithdrawAsset(native.into()),
      ReserveAssetDeposited(foreign.into()),
      DepositAsset {
        assets: AllCounted(2).into(),
        beneficiary: Location::new(
          0,
          [AccountId32 {
            network: None,
            id: recipient.clone().into(),
          }],
        ),
      },
    ]))
    .encode();
    Ok(Self {
      body,
      recipient,
      asset,
      initial_trap_balance,
      initial_recipient_balance,
      meter: WeightMeter::with_limit(cap),
    })
  }

  fn process(&mut self) -> Result<bool, polkadot_sdk::frame_support::traits::ProcessMessageError> {
    RuntimeXcmProcessor::process_message(
      &self.body,
      AggregateMessageOrigin::Parent,
      &mut self.meter,
      &mut [1; 32],
    )
  }

  fn prepare_claim(missing: bool) -> Result<Self, BenchmarkError> {
    let mut fixture = Self::prepare(101, None)?;
    assert_eq!(fixture.process(), Ok(false));
    fixture.verify(false, 0);
    let parent = Location::parent();
    // Make delivery possible, then vary only the second leg's mapping.
    polkadot_sdk::pallet_assets::Asset::<Runtime>::mutate(fixture.asset, |class| {
      class.as_mut().unwrap().min_balance = 100;
    });
    if missing {
      // Synthetic missing leg: the reference host forbids moving a registered location.
      pallet_asset_registry::ForeignAssetMapping::<Runtime>::remove(&parent);
      pallet_asset_registry::ForeignAssetLocationByAssetId::<Runtime>::remove(fixture.asset);
    }
    let cap = MessageQueueServiceWeight::get();
    let native: Asset = (Here, crate::EXISTENTIAL_DEPOSIT).into();
    let foreign: Asset = (parent.clone(), 100u128).into();
    fixture.body = VersionedXcm::from(Xcm::<RuntimeCall>(vec![
      UnpaidExecution {
        weight_limit: Limited(cap),
        check_origin: Some(parent),
      },
      ClaimAsset {
        assets: vec![native, foreign].into(),
        ticket: Location::here(),
      },
      DepositAsset {
        assets: AllCounted(2).into(),
        beneficiary: Location::new(
          0,
          [AccountId32 {
            network: None,
            id: fixture.recipient.clone().into(),
          }],
        ),
      },
    ]))
    .encode();
    fixture.meter = WeightMeter::with_limit(cap);
    crate::System::reset_events();
    Ok(fixture)
  }

  fn verify(&self, delivered: bool, deliveries: u128) {
    self.verify_custody(delivered, deliveries);
    if !delivered {
      crate::System::assert_has_event(crate::RuntimeEvent::PolkadotXcm(
        polkadot_sdk::pallet_xcm::Event::ProcessXcmError {
          origin: Location::parent(),
          error: XcmError::FailedToTransactAsset(""),
          message_id: [1; 32],
        },
      ));
    }
  }

  fn verify_custody(&self, delivered: bool, deliveries: u128) {
    assert_eq!(
      Balances::free_balance(&self.recipient),
      self.initial_recipient_balance + deliveries * crate::EXISTENTIAL_DEPOSIT
    );
    assert_eq!(
      Assets::balance(self.asset, &self.recipient),
      deliveries * 100
    );
    let trap = crate::configs::fixture_trap_account();
    let outstanding = u128::from(!delivered);
    let ed = crate::EXISTENTIAL_DEPOSIT;
    for (location, amount) in [(Location::here(), ed), (Location::parent(), 100)] {
      assert_eq!(
        PolkadotXcm::held_asset_trap(&Location::parent(), &AssetId(location)),
        outstanding * amount
      );
    }
    assert_eq!(Balances::free_balance(&trap), ed + outstanding * ed);
    assert_eq!(
      Assets::balance(self.asset, &trap),
      self.initial_trap_balance + outstanding * 100
    );
  }
}

#[derive(Clone, Copy)]
enum ActorCase {
  Latch,
  Redundant,
  Refusal,
  Rollback,
}

// System Actors exercise the same certified ingress boundary without User authority scaffolding.
struct ActorFixture {
  deposit: Fixture,
  actor: pallet_deos_actors::ActorId,
  count: u32,
  publication: Option<Vec<u8>>,
}

impl ActorFixture {
  fn prepare(case: ActorCase) -> Result<Self, BenchmarkError> {
    let foreign_only = matches!(case, ActorCase::Rollback);
    let redundant = matches!(case, ActorCase::Redundant);
    let refuse = matches!(case, ActorCase::Refusal | ActorCase::Rollback);
    use pallet_deos_actors::{
      ActorContract, AssetFilter, FundingSourcePolicy, Mutability, SourceFilter, Trigger,
    };
    let (asset, _) = preset_parent()?;
    crate::System::set_block_number(1);
    let filter = if foreign_only {
      AssetFilter::Whitelist(
        vec![primitives::AssetKind::Foreign(asset)]
          .try_into()
          .map_err(|_| BenchmarkError::Stop("Actor whitelist exceeds bound"))?,
      )
    } else {
      AssetFilter::Any
    };
    let actor = crate::Actors::next_actor_id();
    let contract = ActorContract {
      trigger: Trigger::address_event(SourceFilter::Any, filter),
      cooldown_blocks: 0,
      window: None,
      steps: Default::default(),
      on_unfunded: pallet_deos_actors::OnUnfunded::Close,
      close_when: None,
      parked_balance_activation: None,
      funding: FundingSourcePolicy::RuntimePolicy,
      auto_close_at_cycle_nonce: None,
    };
    crate::Actors::create_system_actor(
      RuntimeOrigin::root(),
      AccountId::new([77; 32]),
      Mutability::Mutable,
      Some(contract),
    )?;
    let recipient = crate::Actors::active_actor_state(actor)
      .ok_or(BenchmarkError::Stop("missing Actor"))?
      .identity
      .sovereign_account;
    let mut deposit = Fixture::prepare(100, Some(recipient))?;
    let count = pallet_deos_actors::ServiceHeader::<Runtime>::get().count;
    assert!(!crate::Actors::pending_signal(actor));
    assert!(!pallet_deos_actors::ServiceNodes::<Runtime>::contains_key(
      actor
    ));
    if redundant {
      assert_eq!(deposit.process(), Ok(true));
      assert!(crate::Actors::pending_signal(actor));
      // Reset the source and meter for a second identical processor visit.
      let sovereign = LocationToAccountId::convert_location(&Location::parent())
        .ok_or(BenchmarkError::Stop("missing Parent sovereign"))?;
      Balances::force_set_balance(
        RuntimeOrigin::root(),
        sovereign.into(),
        2 * crate::EXISTENTIAL_DEPOSIT,
      )?;
      deposit.meter = WeightMeter::with_limit(MessageQueueServiceWeight::get());
      crate::System::reset_events();
    }
    let publication = redundant.then(|| {
      (
        pallet_deos_actors::ServiceHeader::<Runtime>::get(),
        pallet_deos_actors::ServiceNodes::<Runtime>::get(actor),
      )
        .encode()
    });
    if refuse {
      pallet_deos_actors::ServiceHeader::<Runtime>::mutate(|header| header.count = u32::MAX);
      // Independent adapter control identifies the late failure; the measured
      // processor reports only the executor's normalized transaction error.
      use super::xcm_config::ActorAwareAssetTransactor;
      use polkadot_sdk::{
        frame_support::storage::{TransactionOutcome, with_transaction_unchecked},
        staging_xcm_executor::traits::TransactAsset,
      };
      let probe = || -> Result<(), BenchmarkError> {
        let parent = Location::parent();
        let context = XcmContext {
          origin: Some(parent.clone()),
          message_id: [1; 32],
          topic: None,
        };
        let beneficiary = Location::new(
          0,
          [AccountId32 {
            network: None,
            id: deposit.recipient.clone().into(),
          }],
        );
        if foreign_only {
          let native: Asset = (Here, crate::EXISTENTIAL_DEPOSIT).into();
          let holding = ActorAwareAssetTransactor::withdraw_asset(&native, &parent, Some(&context))
            .map_err(|_| BenchmarkError::Stop("native withdrawal failed"))?;
          ActorAwareAssetTransactor::deposit_asset_with_surplus(
            holding,
            &beneficiary,
            Some(&context),
          )
          .map_err(|_| BenchmarkError::Stop("native deposit failed"))?;
          assert_eq!(
            Balances::free_balance(&deposit.recipient),
            deposit.initial_recipient_balance + crate::EXISTENTIAL_DEPOSIT
          );
          assert!(!crate::Actors::pending_signal(actor));
        }
        let asset: Asset = if foreign_only {
          (parent.clone(), 100u128).into()
        } else {
          (Here, crate::EXISTENTIAL_DEPOSIT).into()
        };
        let holding = if foreign_only {
          ActorAwareAssetTransactor::mint_asset(&asset, &context)
            .map_err(|_| BenchmarkError::Stop("asset mint failed"))?
        } else {
          ActorAwareAssetTransactor::withdraw_asset(&asset, &parent, Some(&context))
            .map_err(|_| BenchmarkError::Stop("asset withdrawal failed"))?
        };
        let before = polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version());
        let (returned, error) = match ActorAwareAssetTransactor::deposit_asset_with_surplus(
          holding,
          &beneficiary,
          Some(&context),
        ) {
          Err(refusal) => refusal,
          Ok(_) => return Err(BenchmarkError::Stop("expected deposit refusal")),
        };
        assert_eq!(
          error,
          XcmError::FailedToTransactAsset("Actors funding precommit failed")
        );
        assert_eq!(returned.assets_iter().collect::<Vec<_>>(), vec![asset]);
        assert_eq!(
          polkadot_sdk::sp_io::storage::root(crate::VERSION.state_version()),
          before
        );
        drop(returned);
        Ok(())
      };
      with_transaction_unchecked(|| TransactionOutcome::Rollback(probe()))?;
    }
    Ok(Self {
      deposit,
      actor,
      count,
      publication,
    })
  }

  fn verify(&self, delivered: bool, redundant: bool) {
    let actor = self.actor;
    let expected = if delivered {
      if redundant { 2 } else { 1 }
    } else {
      0
    };
    self.deposit.verify(delivered, expected);
    assert_eq!(crate::Actors::pending_signal(actor), delivered);
    assert_eq!(
      pallet_deos_actors::ServiceNodes::<Runtime>::contains_key(actor),
      delivered
    );
    let count = pallet_deos_actors::ServiceHeader::<Runtime>::get().count;
    assert_eq!(count, if delivered { self.count + 1 } else { u32::MAX });
    if let Some(publication) = &self.publication {
      assert_eq!(
        &(
          pallet_deos_actors::ServiceHeader::<Runtime>::get(),
          pallet_deos_actors::ServiceNodes::<Runtime>::get(actor)
        )
          .encode(),
        publication
      );
    }
  }
}

mod split;

#[benchmarks]
mod cases {
  use super::*;
  use crate::configs::xcm_config::parent_split::Decision;

  #[benchmark(extra, pov_mode = Measured)]
  fn parent_split_covered() -> Result<(), BenchmarkError> {
    let mut fixture = split::Split::prepare(false, false)?;
    let result;
    #[block]
    {
      result = fixture.process();
    }
    fixture.verify(
      result,
      Decision::Attempted {
        covered: true,
        complete: true,
      },
    );
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn parent_split_rollback() -> Result<(), BenchmarkError> {
    let mut fixture = split::Split::prepare(true, false)?;
    let result;
    #[block]
    {
      result = fixture.process();
    }
    fixture.verify(
      result,
      Decision::Attempted {
        covered: true,
        complete: false,
      },
    );
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn parent_split_deferred() -> Result<(), BenchmarkError> {
    let mut fixture = split::Split::prepare(false, true)?;
    let result;
    #[block]
    {
      result = fixture.process();
    }
    fixture.verify(result, Decision::Deferred);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn exact_claim_success() -> Result<(), BenchmarkError> {
    let mut fixture = Fixture::prepare_claim(false)?;
    let result;
    #[block]
    {
      result = fixture.process();
    }
    assert_eq!(result, Ok(true));
    fixture.verify_custody(true, 1);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn exact_claim_missing_leg() -> Result<(), BenchmarkError> {
    let mut fixture = Fixture::prepare_claim(true)?;
    let result;
    #[block]
    {
      result = fixture.process();
    }
    assert_eq!(result, Ok(false));
    fixture.verify_custody(false, 0);
    crate::System::assert_has_event(crate::RuntimeEvent::PolkadotXcm(
      polkadot_sdk::pallet_xcm::Event::ProcessXcmError {
        origin: Location::parent(),
        error: XcmError::UnknownClaim,
        message_id: [1; 32],
      },
    ));
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_actor_latch() -> Result<(), BenchmarkError> {
    let mut fixture = ActorFixture::prepare(ActorCase::Latch)?;
    let result;
    #[block]
    {
      result = fixture.deposit.process();
    }
    assert_eq!(result, Ok(true));
    fixture.verify(true, false);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_actor_redundant() -> Result<(), BenchmarkError> {
    let mut fixture = ActorFixture::prepare(ActorCase::Redundant)?;
    let result;
    #[block]
    {
      result = fixture.deposit.process();
    }
    assert_eq!(result, Ok(true));
    fixture.verify(true, true);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_actor_refusal() -> Result<(), BenchmarkError> {
    let mut fixture = ActorFixture::prepare(ActorCase::Refusal)?;
    let result;
    #[block]
    {
      result = fixture.deposit.process();
    }
    assert_eq!(result, Ok(false));
    fixture.verify(false, false);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_actor_rollback() -> Result<(), BenchmarkError> {
    let mut fixture = ActorFixture::prepare(ActorCase::Rollback)?;
    let result;
    #[block]
    {
      result = fixture.deposit.process();
    }
    assert_eq!(result, Ok(false));
    fixture.verify(false, false);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_success() -> Result<(), BenchmarkError> {
    let mut fixture = Fixture::prepare(100, None)?;
    let result;
    #[block]
    {
      result = fixture.process();
    }
    assert_eq!(result, Ok(true));
    fixture.verify(true, 1);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_retry_refusal() -> Result<(), BenchmarkError> {
    let mut fixture = Fixture::prepare(101, None)?;
    let result;
    #[block]
    {
      result = fixture.process();
    }
    assert_eq!(result, Ok(false));
    fixture.verify(false, 0);
    Ok(())
  }
}

#[cfg(test)]
pub(crate) mod case_names {
  pub(crate) const CASES: [(&str, bool); 2] = [
    ("mixed_deposit_success", true),
    ("mixed_deposit_retry_refusal", false),
  ];

  pub(crate) const ACTORS: [&str; 4] = [
    "mixed_deposit_actor_latch",
    "mixed_deposit_actor_redundant",
    "mixed_deposit_actor_refusal",
    "mixed_deposit_actor_rollback",
  ];

  pub(crate) const CLAIMS: [&str; 2] = ["exact_claim_success", "exact_claim_missing_leg"];

  pub(crate) const SPLITS: [&str; 3] = [
    "parent_split_covered",
    "parent_split_rollback",
    "parent_split_deferred",
  ];

  pub(crate) fn all() -> impl Iterator<Item = &'static str> {
    CASES
      .map(|(name, _)| name)
      .into_iter()
      .chain(ACTORS)
      .chain(CLAIMS)
      .chain(SPLITS)
  }
}

#[cfg(test)]
use crate::tests::asset_registry_integration_tests::for_each_parent_preset;

#[cfg(test)]
#[test]
fn benchmark_fixtures_refuse_preset_parent_drift_before_setup() {
  use polkadot_sdk::{
    frame_support::assert_storage_noop,
    pallet_assets::{Asset as Classes, AssetStatus},
    sp_io::TestExternalities,
  };

  for_each_parent_preset(|preset, parent| {
    let reject = |reason: &'static str, corrupt: fn(u32, ParentClass)| {
      let setup = TestExternalities::new(parent.clone()).execute_with(|| {
        let (id, class) = preset_parent()?;
        corrupt(id, class);
        assert_storage_noop!({
          for error in [
            Fixture::prepare(100, None).err(),
            ActorFixture::prepare(ActorCase::Latch).err(),
            split::Split::prepare(false, false).err(),
          ] {
            assert_eq!(error, Some(BenchmarkError::Stop(reason)), "{preset}");
          }
        });
        Ok(())
      });
      assert_eq!(setup, Ok::<_, BenchmarkError>(()), "{preset}");
    };
    reject("invalid preset Parent mapping", |id, _| {
      pallet_asset_registry::ForeignAssetLocationByAssetId::<Runtime>::remove(id);
    });
    reject("invalid preset Parent class", |id, mut class| {
      class.issuer = AccountId::new([76; 32]);
      Classes::<Runtime>::insert(id, class);
    });
    reject("invalid preset Parent class", |id, mut class| {
      class.status = AssetStatus::Frozen;
      Classes::<Runtime>::insert(id, class);
    });
    reject("invalid preset Parent class", |id, mut class| {
      class.min_balance = 2;
      Classes::<Runtime>::insert(id, class);
    });
  });
}

#[cfg(test)]
#[test]
fn mixed_deposit_extras_verify_through_the_real_processor() {
  use crate::tests::common::{assert_benchmark_parent, with_benchmarking_host};
  use polkadot_sdk::frame_benchmarking::Benchmarking;
  let regular = <Pallet<Runtime> as Benchmarking>::benchmarks(false);
  assert!(regular.is_empty());
  let extra = <Pallet<Runtime> as Benchmarking>::benchmarks(true);
  assert_eq!(extra.len(), 11);
  let names: alloc::collections::BTreeSet<_> = extra.into_iter().map(|entry| entry.name).collect();
  assert_eq!(names.len(), 11);
  for_each_parent_preset(|_, parent| {
    for name in case_names::all() {
      assert!(names.contains(name.as_bytes()));
      with_benchmarking_host(parent.clone(), |host| {
        let rows =
          <Pallet<Runtime> as Benchmarking>::run_benchmark(name.as_bytes(), &[], &[], true, 1);
        assert_eq!(rows.map(|rows| rows.len()), Ok(1), "{name}");
        assert_benchmark_parent(host, parent, name);
      });
    }
  });
}
