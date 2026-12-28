//! Native-only fee boundary for the funded Rococo split. No production rates or admission.
use super::*;
use crate::{
  MessageQueue, System,
  tests::production_block_replay::{
    parent_dmp::{RELAY_SPLIT_PAYLOAD, SPLIT_FEE},
    preset_genesis_storage,
  },
};
use frame_support::{
  traits::{
    EnqueueMessage, Get, ProcessMessage, ProcessMessageError, QueueFootprintQuery, ServiceQueues,
    fungibles::Inspect,
  },
  weights::{
    WeightMeter,
    constants::{WEIGHT_PROOF_SIZE_PER_MB, WEIGHT_REF_TIME_PER_SECOND},
  },
};
use polkadot_sdk::{
  cumulus_primitives_core::AggregateMessageOrigin, pallet_message_queue::Event as QueueEvent,
  sp_io::TestExternalities,
};
use std::cell::Cell;
use terminal_capacity::{local, ticket_key};
use xcm_builder::{FixedRateOfFungible, TakeRevenue};
use xcm_executor::traits::WeightTrader;

mod covered;
pub(in crate::configs) mod deferred;

const PRINCIPAL: Balance = 3_000_000_000_000;
type Trader = (NativeTrader, FixedRateOfFungible<Rate, Revenue>);

#[derive(Clone, Copy)]
struct Trial {
  price: Balance,
  defer_shortfall: bool,
  // Immutable policy input; observations never decide admission.
  window: Option<Weight>,
  visits: u32,
  covered_attempts: u32,
}

thread_local! {
  static TRIAL: Cell<Option<Trial>> = const { Cell::new(None) };
}

// Choose synthetic rates on either side of the offer, not an exchange rate for Parent.
struct Rate;
impl Get<(AssetId, u128, u128)> for Rate {
  fn get() -> (AssetId, u128, u128) {
    let price = TRIAL.get().unwrap().price;
    let weight = UnitWeightCost::get().saturating_mul(6);
    let rate =
      |amount: u128, unit: u64, used: u64| (amount * u128::from(unit)).div_ceil(u128::from(used));
    (
      AssetId(Location::parent()),
      rate(price / 2, WEIGHT_REF_TIME_PER_SECOND, weight.ref_time()),
      rate(
        price - price / 2,
        WEIGHT_PROOF_SIZE_PER_MB,
        weight.proof_size(),
      ),
    )
  }
}

use parent_split::sink;

struct TrialQuote;
impl Get<Balance> for TrialQuote {
  fn get() -> Balance {
    TRIAL.get().unwrap().price
  }
}

struct Revenue;
impl TakeRevenue for Revenue {
  fn take_revenue(revenue: AssetsInHolding) {
    // Resolve the actual foreign credit, without invoking Actor ingress or issuing a replacement.
    assert!(ForeignAssetsTransactor::deposit_asset(revenue, &local(sink()), None).is_ok());
  }
}

// The original price-boundary control remains limited to the exact relay fixture.
pub(in crate::configs) fn process_split(
  body: &[u8],
  meter: &mut WeightMeter,
  id: &mut XcmHash,
) -> Option<Result<bool, ProcessMessageError>> {
  let trial = TRIAL.get()?;
  if let Some(window) = trial.window {
    use parent_split::Decision;
    let decision =
      parent_split::process::<TrialQuote>(&AggregateMessageOrigin::Parent, body, meter, id, window);
    let mut observed = trial;
    if matches!(decision, Decision::Deferred | Decision::Attempted { .. }) {
      observed.visits += 1;
    }
    if matches!(decision, Decision::Attempted { covered: true, .. }) {
      observed.covered_attempts += 1;
    }
    TRIAL.set(Some(observed));
    return decision.queue_result();
  }
  if body != RELAY_SPLIT_PAYLOAD {
    return None;
  }
  type Processor = xcm_builder::ProcessXcmMessage<
    AggregateMessageOrigin,
    XcmExecutor<ConfigWithTrap<ExactClaims, Trader>>,
    RuntimeCall,
  >;
  let wire = xcm::VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut &body[..]).unwrap();
  let required = PolkadotXcm::query_xcm_weight(wire).unwrap();
  assert_eq!(required, UnitWeightCost::get().saturating_mul(6));
  let quote = Trader::new()
    .quote_weight(
      required,
      AssetId(Location::parent()),
      &XcmContext::with_message_id(*id),
    )
    .unwrap();
  assert_eq!(quote, (Location::parent(), trial.price).into());
  let result = if trial.defer_shortfall && matches!(quote.fun, Fungible(n) if n > SPLIT_FEE) {
    // Diagnostic only: this quote check is not priced by the runtime.
    Err(ProcessMessageError::Yield)
  } else {
    Processor::process_message(body, AggregateMessageOrigin::Parent, meter, id)
  };
  // A no-progress round can revisit this head within the same service call.
  TRIAL.set(Some(Trial {
    visits: trial.visits + 1,
    ..trial
  }));
  Some(result)
}

fn service(price: Balance, defer_shortfall: bool) {
  let trial = run_service(price, defer_shortfall, None);
  let deferred = defer_shortfall && price > SPLIT_FEE;
  assert_eq!(trial.visits, if deferred { 2 } else { 1 });
}

fn service_queues() -> Weight {
  MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get())
}

fn run_service(price: Balance, defer_shortfall: bool, window: Option<Weight>) -> Trial {
  with_trial(price, defer_shortfall, window, service_queues).1
}

pub(crate) fn with_split_cover<T>(run: impl FnOnce() -> T) -> T {
  with_trial(SPLIT_FEE + 1, false, Some(parent_split::attempt()), run).0
}

fn with_trial<T>(
  price: Balance,
  defer_shortfall: bool,
  window: Option<Weight>,
  run: impl FnOnce() -> T,
) -> (T, Trial) {
  struct Reset;
  impl Drop for Reset {
    fn drop(&mut self) {
      TRIAL.set(None);
    }
  }
  let trial = Trial {
    price,
    defer_shortfall,
    window,
    visits: 0,
    covered_attempts: 0,
  };
  assert!(TRIAL.replace(Some(trial)).is_none());
  let _reset = Reset;
  (run(), TRIAL.get().unwrap())
}

fn check_delivery(id: u32, price: Balance) {
  let paid = price <= SPLIT_FEE;
  let charged = if paid { price } else { 0 };
  let delivered = if paid { PRINCIPAL } else { 0 };
  let trapped = SPLIT_FEE - charged;
  let origin = AggregateMessageOrigin::Parent;
  assert_eq!(MessageQueue::footprint(origin), Default::default());
  let mut results = Vec::new();
  let mut errors = Vec::new();
  let mut traps = Vec::new();
  for record in System::events() {
    match record.event {
      RuntimeEvent::MessageQueue(QueueEvent::Processed { success, .. }) => results.push(success),
      RuntimeEvent::PolkadotXcm(pallet_xcm::Event::ProcessXcmError { error, .. }) => {
        errors.push(error)
      }
      RuntimeEvent::PolkadotXcm(pallet_xcm::Event::AssetsTrapped { origin, assets, .. }) => {
        traps.push((origin, assets));
      }
      _ => (),
    }
  }
  assert_eq!(results, [paid]);
  assert_eq!(errors, (!paid).then_some(XcmError::TooExpensive).as_slice());
  let parent = Location::parent();
  let expected = (trapped > 0).then(|| {
    let assets = xcm::VersionedAssets::from(xcm::latest::Assets::from((parent.clone(), trapped)));
    assert_eq!(
      PolkadotXcm::asset_trap(&ticket_key(parent.clone(), trapped)),
      1
    );
    (parent, assets)
  });
  assert_eq!(traps, expected.as_slice());
  assert_eq!(
    PolkadotXcm::asset_trap(&ticket_key(Location::parent(), PRINCIPAL)),
    0
  );
  assert_eq!(Assets::balance(id, &AccountId::new([9; 32])), delivered);
  assert_eq!(Assets::balance(id, &sink()), charged);
  assert_eq!(Assets::total_issuance(id), delivered + charged + trapped);
}

#[test]
fn covered_parent_split_preserves_principal() {
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = preset_genesis_storage(&[], &preset);
    for price in [SPLIT_FEE + 1, SPLIT_FEE, SPLIT_FEE - 1] {
      TestExternalities::new(genesis.clone()).execute_with(|| {
        System::set_block_number(1);
        let id = AssetRegistry::location_to_asset(Location::parent()).unwrap();
        let native = (Balances::total_issuance(), Balances::free_balance(sink()));
        MessageQueue::enqueue_message(
          RELAY_SPLIT_PAYLOAD.try_into().unwrap(),
          AggregateMessageOrigin::Parent,
        );
        let allowance = if price > SPLIT_FEE {
          parent_split::attempt()
        } else {
          Weight::zero()
        };
        let trial = run_service(price, false, Some(allowance));
        assert_eq!(trial.covered_attempts, u32::from(price > SPLIT_FEE));
        check_delivery(id, price.min(SPLIT_FEE));
        assert_eq!(trial.visits, 1);
        assert_eq!(
          (Balances::total_issuance(), Balances::free_balance(sink())),
          native
        );
      });
    }
  }
}

#[test]
fn parent_split_price_boundary() {
  for preset in crate::genesis_config_presets::preset_names() {
    let genesis = preset_genesis_storage(&[], &preset);
    for (price, defer) in [
      (SPLIT_FEE, false),
      (SPLIT_FEE - 1, false),
      (SPLIT_FEE + 1, false),
      (SPLIT_FEE + 1, true),
    ] {
      TestExternalities::new(genesis.clone()).execute_with(|| {
        System::set_block_number(1);
        let id = AssetRegistry::location_to_asset(Location::parent()).unwrap();
        let native = (Balances::total_issuance(), Balances::free_balance(sink()));
        let parent = AggregateMessageOrigin::Parent;
        MessageQueue::enqueue_message(RELAY_SPLIT_PAYLOAD.try_into().unwrap(), parent.clone());
        if defer {
          let page = || {
            pallet_message_queue::Pages::<Runtime>::get(parent.clone(), 0)
              .unwrap()
              .encode()
          };
          let queued = page();
          assert!(queued.ends_with(RELAY_SPLIT_PAYLOAD));
          let events = System::events();
          for _ in 0..2 {
            service(price, true);
            assert_eq!(page(), queued);
            assert_eq!(MessageQueue::footprint(parent.clone()).storage.count, 1);
            assert_eq!(Assets::total_issuance(id), 0);
            assert_eq!(
              PolkadotXcm::asset_trap(&ticket_key(Location::parent(), SPLIT_FEE)),
              0
            );
            assert_eq!(System::events(), events);
          }
          // Change only the test quote. Yield cannot fund its own shortfall.
          service(SPLIT_FEE, true);
          check_delivery(id, SPLIT_FEE);
          MessageQueue::service_queues(crate::configs::MessageQueueServiceWeight::get());
          check_delivery(id, SPLIT_FEE);
        } else {
          service(price, false);
          check_delivery(id, price);
        }
        assert_eq!(
          (Balances::total_issuance(), Balances::free_balance(sink())),
          native
        );
      });
    }
  }
}
