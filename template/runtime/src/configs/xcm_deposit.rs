//! Raw whole-processor diagnostics. The benchmarking MessageQueue uses a no-op processor.
use super::{MessageQueueServiceWeight, RuntimeXcmProcessor, xcm_config::LocationToAccountId};
use crate::{
  AccountId, AssetRegistry, Assets, Balances, PolkadotXcm, Runtime, RuntimeCall, RuntimeOrigin,
};
use alloc::{vec, vec::Vec};
use codec::Encode;
use polkadot_sdk::{
  cumulus_primitives_core::AggregateMessageOrigin,
  frame_benchmarking::v2::*,
  frame_support::{traits::ProcessMessage, weights::WeightMeter},
  frame_system,
  sp_core::H256,
  sp_io::hashing::blake2_256,
  staging_xcm::{VersionedAssets, VersionedXcm, latest::prelude::*},
  staging_xcm_executor::traits::ConvertLocation,
};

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
  fn prepare(minimum: u128) -> Self {
    crate::System::set_block_number(1);
    let parent = Location::parent();
    AssetRegistry::register_foreign_asset(
      RuntimeOrigin::root(),
      parent.clone(),
      primitives::assets::CurrencyMetadata {
        name: b"Relay Reserve".to_vec(),
        symbol: b"RLY".to_vec(),
        decimals: 12,
      },
      minimum,
      true,
    )
    .expect("fresh relay reserve class");
    let asset = AssetRegistry::location_to_asset(parent.clone()).unwrap();
    let sovereign = LocationToAccountId::convert_location(&parent).unwrap();
    let ed = crate::EXISTENTIAL_DEPOSIT;
    Balances::force_set_balance(RuntimeOrigin::root(), sovereign.into(), 2 * ed).unwrap();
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
    Self {
      body,
      recipient,
      asset,
      trap,
      meter: WeightMeter::with_limit(cap),
    }
  }

  fn process(&mut self) -> Result<bool, polkadot_sdk::frame_support::traits::ProcessMessageError> {
    RuntimeXcmProcessor::process_message(
      &self.body,
      AggregateMessageOrigin::Parent,
      &mut self.meter,
      &mut [1; 32],
    )
  }

  fn verify(&self, delivered: bool) {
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
}

#[benchmarks]
mod cases {
  use super::*;

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_success() {
    let mut fixture = Fixture::prepare(100);
    let result;
    #[block]
    {
      result = fixture.process();
    }
    assert_eq!(result, Ok(true));
    fixture.verify(true);
  }

  #[benchmark(extra, pov_mode = Measured)]
  fn mixed_deposit_retry_refusal() {
    let mut fixture = Fixture::prepare(101);
    let result;
    #[block]
    {
      result = fixture.process();
    }
    assert_eq!(result, Ok(false));
    fixture.verify(false);
  }
}

#[cfg(test)]
#[test]
fn mixed_deposit_extras_verify_through_the_real_processor() {
  use crate::tests::common::{benchmarking_storage, new_test_ext, with_benchmarking_host};
  use polkadot_sdk::frame_benchmarking::Benchmarking;
  let regular = <Pallet<Runtime> as Benchmarking>::benchmarks(false);
  assert!(regular.is_empty());
  let extra = <Pallet<Runtime> as Benchmarking>::benchmarks(true);
  for name in ["mixed_deposit_success", "mixed_deposit_retry_refusal"] {
    assert!(extra.iter().any(|entry| entry.name == name.as_bytes()));
    with_benchmarking_host(benchmarking_storage(new_test_ext()), |_| {
      let rows =
        <Pallet<Runtime> as Benchmarking>::run_benchmark(name.as_bytes(), &[], &[], true, 1)
          .unwrap();
      assert_eq!(rows.len(), 1);
    });
  }
}
