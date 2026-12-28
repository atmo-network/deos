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

fn amount(asset: &Asset) -> Option<Balance> {
  match asset.fun {
    Fungible(n) if n > 0 && asset.id.0 == Location::parent() => Some(n),
    _ => None,
  }
}

// Neither the topic nor the destination is proof of a recovery entitlement.
pub(crate) fn split(body: &[u8]) -> Option<(Balance, Balance)> {
  let VersionedXcm::V5(message) =
    VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut &body[..]).ok()?
  else {
    return None;
  };
  let [
    ReserveAssetDeposited(fees),
    PayFees { asset },
    ReserveAssetDeposited(principal),
    ClearOrigin,
    DepositAsset {
      assets: Wild(AllCounted(1)),
      beneficiary,
    },
    SetTopic(_),
  ] = message.inner()
  else {
    return None;
  };
  let [leg] = principal.inner().as_slice() else {
    return None;
  };
  if fees.inner().as_slice() != core::slice::from_ref(asset)
    || !matches!(
      beneficiary.unpack(),
      (0, [AccountId32 { network: None, .. }])
    )
  {
    return None;
  }
  Some((amount(asset)?, amount(leg)?))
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
    let offered = payment.assets_iter().next().and_then(|a| amount(&a));
    let Some(offer) = offered.filter(|_| {
      payment.len() == 1
        && weight == execution()
        && context.origin == Some(Location::parent())
        && price > 0
    }) else {
      return Err((payment, XcmError::TooExpensive));
    };
    let charge: Asset = (Location::parent(), offer.min(price)).into();
    let Ok(credit) = payment.try_take(charge.into()) else {
      return Err((payment, XcmError::NotHoldingFees));
    };
    let destination = Location::new(
      0,
      [AccountId32 {
        network: None,
        id: sink().into(),
      }],
    );
    if let Err((unspent, error)) =
      ForeignAssetsTransactor::deposit_asset(credit, &destination, Some(context))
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

pub(crate) fn execution() -> Weight {
  UnitWeightCost::get().saturating_mul(6)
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
  if *origin != AggregateMessageOrigin::Parent {
    return Decision::Unmatched;
  }
  if meter.try_consume(CHECK).is_err() {
    return Decision::NoRecognitionBudget;
  }
  let Some((offer, principal)) = split(body) else {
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
  let complete = has_room(offer, principal, price)
    && matches!(
      xcm_builder::ProcessXcmMessage::<
        AggregateMessageOrigin,
        XcmExecutor<ConfigWithTrap<ExactClaims, Collect<Quote>>>,
        RuntimeCall,
      >::process_message(body, origin.clone(), reserved.as_mut().unwrap_or(meter), id),
      Ok(true)
    );
  Decision::Attempted { covered, complete }
}

fn has_room(offer: Balance, principal: Balance, price: Balance) -> bool {
  let Some(class) = AssetRegistry::location_to_asset(Location::parent()) else {
    return false;
  };
  // Issue saturates; Balanced::deposit also checks supply + the credit being resolved.
  // Excess fee stays issued through the principal deposit. No second mint occurs.
  let room = Balance::MAX - Assets::total_issuance(class);
  let Some(after_offer) = room.checked_sub(offer) else {
    return false;
  };
  after_offer >= offer.min(price) && after_offer / 2 >= principal
}
