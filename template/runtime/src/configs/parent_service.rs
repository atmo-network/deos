//! Shortfall admission for ordinary queue service. Not bound to production processing.
use polkadot_sdk::{
  frame_support::weights::{Weight, WeightMeter},
  pallet_message_queue::WeightInfo,
};

/// The five charges before the first processor call in pallet-message-queue 55.
pub fn single_head_control<W: WeightInfo>() -> Weight {
  W::bump_service_head()
    .saturating_add(W::service_queue_base())
    .saturating_add(W::ready_ring_unknit())
    .saturating_add(W::service_page_base_completion().max(W::service_page_base_no_completion()))
    .saturating_add(W::service_page_item())
}

/// Recognition has already been charged. Only the initial queue overhead is outside
/// the window: all prior work, even from other origins, reduces eligibility. Prepay
/// the rest on the shared meter before any fallible work. Storage rollback cannot
/// undo that debit; the executor can use only its own slice of the reservation.
pub fn reserve_shortfall<W: WeightInfo>(
  service: &mut WeightMeter,
  window: Weight,
  recognition: Weight,
  collection: Weight,
  execution: Weight,
) -> Option<WeightMeter> {
  let used = service
    .consumed()
    .checked_sub(&single_head_control::<W>())?;
  if used.any_lt(recognition) {
    return None;
  }
  let remaining = collection.checked_add(&execution)?;
  window.checked_sub(&used)?.checked_sub(&remaining)?;
  service.try_consume(remaining).ok()?;
  Some(WeightMeter::with_limit(execution))
}
