//! Shared native and benchmark-only Parent split processor. The caller owns the
//! item transaction and must roll it back on Yield. No production price or binding.
use super::*;
use crate::configs::parent_service::reserve_shortfall;
use frame_support::{
  traits::{Get, ProcessMessage, ProcessMessageError, fungibles::Inspect},
  weights::WeightMeter,
};
use polkadot_sdk::cumulus_primitives_core::AggregateMessageOrigin;
use xcm::VersionedXcm;
use xcm_executor::traits::WeightTrader;

pub(crate) type QueueWeights = <Runtime as pallet_message_queue::Config>::WeightInfo;

// The quoted six-instruction benchmark profile requires the relay's trailing topic.
pub(crate) fn split(body: &[u8]) -> Option<(Balance, Balance, AccountId)> {
  let VersionedXcm::V5(message) =
    VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut &body[..]).ok()?
  else {
    return None;
  };
  if message.inner().len() != 6 {
    return None;
  }
  queue::parent_split(&message)
}

// PayFees runs before the principal reserve instruction. Resolve only that actual credit,
// synchronously: a Drop-based revenue callback cannot report a failed deposit.
struct Collect<Quote>(core::marker::PhantomData<Quote>);
impl<Quote: Get<Balance>> WeightTrader for Collect<Quote> {
  fn new() -> Self {
    Self(core::marker::PhantomData)
  }

  fn buy_weight(
    &mut self,
    weight: Weight,
    mut payment: AssetsInHolding,
    context: &XcmContext,
  ) -> Result<AssetsInHolding, (AssetsInHolding, XcmError)> {
    let price = Quote::get();
    let offered = payment
      .assets_iter()
      .next()
      .and_then(|a| queue::parent_amount(&a));
    let Some(offer) = offered.filter(|_| {
      payment.len() == 1
        && weight == instructions()
        && context.origin == Some(Location::parent())
        && price > 0
    }) else {
      return Err((payment, XcmError::TooExpensive));
    };
    let Some(class) = AssetRegistry::location_to_asset(Location::parent()) else {
      return Err((payment, XcmError::AssetNotFound));
    };
    let id = AssetId(Location::parent());
    let charge: Asset = (id.clone(), offer.min(price)).into();
    let Ok(credit) = payment.try_take(charge.into()) else {
      return Err((payment, XcmError::NotHoldingFees));
    };
    if let Err((unspent, error)) =
      ActorAwareAssetTransactor::resolve_foreign(credit, id, class, &sink(), || Ok(()))
    {
      payment.subsume_assets(unspent);
      return Err((payment, error));
    }
    Ok(payment)
  }
}

pub(crate) fn sink() -> AccountId {
  <Runtime as pallet_deos_actors::Config>::FeeSink::get()
}

fn instructions() -> Weight {
  UnitWeightCost::get().saturating_mul(6)
}

pub(crate) fn execution() -> Weight {
  // The closed program only holds Parent. Surplus and principal merge before
  // the terminal deposit, including on refusal of either credit.
  instructions().saturating_add(queue::trap_bound(1))
}

// Synthetic admission units exercise both axes without asserting physical sufficiency.
pub(crate) const CHECK: Weight = Weight::from_parts(17, 23);
pub(crate) const COLLECTION: Weight = Weight::from_parts(29, 31);

pub(crate) fn attempt() -> Weight {
  CHECK + execution() + COLLECTION
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decision {
  Unmatched,
  NoRecognitionBudget,
  Deferred,
  Attempted { covered: bool, complete: bool },
}

impl Decision {
  pub(crate) fn queue_result(&self) -> Option<Result<bool, ProcessMessageError>> {
    match self {
      Self::Unmatched => None,
      Self::Attempted { complete: true, .. } => Some(Ok(true)),
      // Ok(false) would commit incomplete XCM and retire the item.
      _ => Some(Err(ProcessMessageError::Yield)),
    }
  }
}

/// Quote must be stable from admission through PayFees. Non-Parent traffic never
/// enters this path. Unmatched Parent traffic continues to the ordinary processor.
pub(crate) fn process<Quote: Get<Balance>>(
  origin: &AggregateMessageOrigin,
  body: &[u8],
  meter: &mut WeightMeter,
  id: &mut XcmHash,
  window: Weight,
) -> Decision {
  process_with::<Quote, ActorAwareAssetTransactor>(origin, body, meter, id, window)
}

pub(super) fn process_with<Quote: Get<Balance>, Transactor: TransactAsset>(
  origin: &AggregateMessageOrigin,
  body: &[u8],
  meter: &mut WeightMeter,
  id: &mut XcmHash,
  window: Weight,
) -> Decision {
  if *origin != AggregateMessageOrigin::Parent {
    return Decision::Unmatched;
  }
  if meter.try_consume(CHECK).is_err() {
    return Decision::NoRecognitionBudget;
  }
  let Some((offer, principal, _)) = split(body) else {
    return Decision::Unmatched;
  };
  let price = Quote::get();
  if price == 0 {
    return Decision::Deferred;
  }
  let covered = offer < price;
  let mut reserved = if covered {
    let Some(child) =
      reserve_shortfall::<QueueWeights>(meter, window, CHECK, COLLECTION, execution())
    else {
      return Decision::Deferred;
    };
    Some(child)
  } else {
    if !meter.can_consume(execution() + COLLECTION) {
      return Decision::Deferred;
    }
    meter.consume(COLLECTION);
    None
  };
  let complete = has_room(offer, principal)
    && matches!(
      xcm_builder::ProcessXcmMessage::<
        AggregateMessageOrigin,
        XcmExecutor<ConfigWithTrap<ExactClaims, Collect<Quote>, Transactor>>,
        RuntimeCall,
      >::process_message(body, origin.clone(), reserved.as_mut().unwrap_or(meter), id),
      Ok(true)
    );
  Decision::Attempted { covered, complete }
}

fn has_room(offer: Balance, principal: Balance) -> bool {
  let Some(class) = AssetRegistry::location_to_asset(Location::parent()) else {
    return false;
  };
  // Both reserve credits are issued exactly once. Fee surplus stays issued.
  offer
    .checked_add(principal)
    .and_then(|amount| Assets::total_issuance(class).checked_add(amount))
    .is_some()
}
