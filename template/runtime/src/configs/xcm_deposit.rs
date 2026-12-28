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
  sp_core::H256,
  sp_io::hashing::blake2_256,
  staging_xcm::{VersionedAssets, VersionedXcm, latest::prelude::*},
  staging_xcm_executor::traits::ConvertLocation,
};

type ExactClaimProcessor = polkadot_sdk::staging_xcm_builder::ProcessXcmMessage<
  AggregateMessageOrigin,
  polkadot_sdk::staging_xcm_executor::XcmExecutor<
    super::xcm_config::ConfigWithTrap<super::xcm_config::ExactClaims>,
  >,
  RuntimeCall,
>;

pub struct Pallet<T: Config>(core::marker::PhantomData<T>);
pub trait Config: frame_system::Config {}
impl Config for Runtime {}

struct Fixture {
  body: Vec<u8>,
  recipient: AccountId,
  asset: u32,
  trap: H256,
  meter: WeightMeter,
}

impl Fixture {
  fn prepare(minimum: u128) -> Result<Self, BenchmarkError> {
    crate::System::set_block_number(1);
    let parent = Location::parent();
    let asset = AssetRegistry::location_to_asset(parent.clone())
      .ok_or(BenchmarkError::Stop("missing preset Parent mapping"))?;
    // Vary only the fresh-account threshold, outside the measured processor.
    let mut class = polkadot_sdk::pallet_assets::Asset::<Runtime>::get(asset)
      .ok_or(BenchmarkError::Stop("missing preset Parent class"))?;
    if class.supply != 0 || class.accounts != 0 || !class.is_sufficient {
      return Err(BenchmarkError::Stop(
        "expected empty sufficient Parent class",
      ));
    }
    class.min_balance = minimum;
    polkadot_sdk::pallet_assets::Asset::<Runtime>::insert(asset, class);
    let sovereign = LocationToAccountId::convert_location(&parent)
      .ok_or(BenchmarkError::Stop("missing Parent sovereign"))?;
    let ed = crate::EXISTENTIAL_DEPOSIT;
    Balances::force_set_balance(RuntimeOrigin::root(), sovereign.into(), 2 * ed)?;
    let recipient = AccountId::new([76; 32]);
    assert!(!crate::System::account_exists(&recipient));
    let native: Asset = (Here, ed).into();
    let foreign: Asset = (parent.clone(), 100u128).into();
    let both: polkadot_sdk::staging_xcm::latest::Assets =
      vec![native.clone(), foreign.clone()].into();
    let trap = H256::from(blake2_256(
      &(parent.clone(), VersionedAssets::from(both)).encode(),
    ));
    assert_eq!(PolkadotXcm::asset_trap(&trap), 0);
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
      trap,
      meter: WeightMeter::with_limit(cap),
    })
  }

  fn process<P: ProcessMessage<Origin = AggregateMessageOrigin>>(
    &mut self,
  ) -> Result<bool, polkadot_sdk::frame_support::traits::ProcessMessageError> {
    P::process_message(
      &self.body,
      AggregateMessageOrigin::Parent,
      &mut self.meter,
      &mut [1; 32],
    )
  }

  fn prepare_claim(missing: bool) -> Result<Self, BenchmarkError> {
    let mut fixture = Self::prepare(101)?;
    assert_eq!(fixture.process::<RuntimeXcmProcessor>(), Ok(false));
    fixture.verify(false);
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

  fn verify(&self, delivered: bool) {
    self.verify_custody(delivered);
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

  fn verify_custody(&self, delivered: bool) {
    assert_eq!(
      Balances::free_balance(&self.recipient),
      if delivered {
        crate::EXISTENTIAL_DEPOSIT
      } else {
        0
      }
    );
    assert_eq!(
      Assets::balance(self.asset, &self.recipient),
      if delivered { 100 } else { 0 }
    );
    assert_eq!(PolkadotXcm::asset_trap(&self.trap), u32::from(!delivered));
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
      result = fixture.process::<ExactClaimProcessor>();
    }
    assert_eq!(result, Ok(true));
    fixture.verify_custody(true);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn exact_claim_missing_leg() -> Result<(), BenchmarkError> {
    let mut fixture = Fixture::prepare_claim(true)?;
    let result;
    #[block]
    {
      result = fixture.process::<ExactClaimProcessor>();
    }
    assert_eq!(result, Ok(false));
    fixture.verify_custody(false);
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
  fn mixed_deposit_success() -> Result<(), BenchmarkError> {
    let mut fixture = Fixture::prepare(100)?;
    let result;
    #[block]
    {
      result = fixture.process::<RuntimeXcmProcessor>();
    }
    assert_eq!(result, Ok(true));
    fixture.verify(true);
    Ok(())
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_retry_refusal() -> Result<(), BenchmarkError> {
    let mut fixture = Fixture::prepare(101)?;
    let result;
    #[block]
    {
      result = fixture.process::<RuntimeXcmProcessor>();
    }
    assert_eq!(result, Ok(false));
    fixture.verify(false);
    Ok(())
  }
}

#[cfg(test)]
#[test]
fn mixed_deposit_extras_verify_through_the_real_processor() {
  use crate::tests::{
    common::with_benchmarking_host, production_block_replay::preset_genesis_storage,
  };
  use polkadot_sdk::frame_benchmarking::Benchmarking;
  let regular = <Pallet<Runtime> as Benchmarking>::benchmarks(false);
  assert!(regular.is_empty());
  let extra = <Pallet<Runtime> as Benchmarking>::benchmarks(true);
  for name in [
    "mixed_deposit_success",
    "mixed_deposit_retry_refusal",
    "exact_claim_success",
    "exact_claim_missing_leg",
    "parent_split_covered",
    "parent_split_rollback",
    "parent_split_deferred",
  ] {
    assert!(extra.iter().any(|entry| entry.name == name.as_bytes()));
    let preset = polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET.into();
    with_benchmarking_host(preset_genesis_storage(&[], &preset), |_| {
      let rows =
        <Pallet<Runtime> as Benchmarking>::run_benchmark(name.as_bytes(), &[], &[], true, 1)
          .unwrap();
      assert_eq!(rows.len(), 1);
    });
  }
  #[cfg(feature = "runtime-benchmarks")]
  {
    let preset = polkadot_sdk::sp_genesis_builder::DEV_RUNTIME_PRESET.into();
    with_benchmarking_host(preset_genesis_storage(&[], &preset), |_| {
      let mut fixture = Fixture::prepare_claim(true).unwrap();
      assert_eq!(fixture.process::<RuntimeXcmProcessor>(), Ok(false));
      fixture.verify_custody(false);
      crate::System::assert_has_event(crate::RuntimeEvent::PolkadotXcm(
        polkadot_sdk::pallet_xcm::Event::ProcessXcmError {
          origin: Location::parent(),
          error: XcmError::UnknownClaim,
          message_id: [1; 32],
        },
      ));
    });
  }
}
