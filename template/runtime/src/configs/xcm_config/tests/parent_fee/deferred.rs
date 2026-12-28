//! Single-full native trial only. One retained instruction, one local wakeup.
//! No reserve instruction executes until the original split can settle atomically.
use super::*;
use crate::configs::parent_service::reserve_shortfall;
use codec::{Decode, DecodeAll};
use frame_support::{
  BoundedVec,
  traits::tokens::{DepositConsequence, Provenance},
};
use parent_split::{CHECK, COLLECTION, QueueWeights, execution};
use polkadot_sdk::sp_io::{hashing::blake2_256, storage};

const KEY: &[u8] = b":test:deferred-parent";
const WAKE: [u8; 8] = *b"DMPRETRY";

#[derive(Encode, Decode)]
struct Pending {
  head: crate::Hash,
  class: u32,
  quote: Balance,
  body: BoundedVec<u8, ConstU32<256>>,
}

fn pending() -> Option<Pending> {
  storage::get(KEY).map(|raw| Pending::decode_all(&mut &raw[..]).expect("valid deferred split"))
}

pub(crate) fn retained() -> Option<(crate::Hash, u32, Vec<u8>)> {
  pending().map(|p| (p.head, p.class, p.body.into_inner()))
}

// Decode the destination only after the shared recognizer accepted the complete program.
// This is an instruction to replay, not an authority to claim or change the destination.
fn recipient(mut body: &[u8]) -> Option<AccountId> {
  let VersionedXcm::V5(msg) =
    VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut body).ok()?
  else {
    return None;
  };
  let DepositAsset { beneficiary, .. } = msg.inner().get(4)? else {
    return None;
  };
  LocationToAccountId::convert_location(beneficiary)
}

fn room(class: u32, after: Balance, offer: Balance, principal: Balance, quote: Balance) -> bool {
  (Balance::MAX - Assets::total_issuance(class))
    .checked_sub(after)
    .and_then(|left| left.checked_sub(offer))
    .is_some_and(|left| left >= offer.min(quote) && left / 2 >= principal)
}

// Only the stamped ingress profile invokes this adapter. MessageQueue owns the
// transaction, including enqueue/rollback of the independent local wakeup.
pub(in crate::configs) fn process_deferred(
  origin: &AggregateMessageOrigin,
  message: &[u8],
  meter: &mut WeightMeter,
  id: &mut XcmHash,
) -> Option<Result<bool, ProcessMessageError>> {
  let trial = TRIAL.get()?;
  let window = trial.window?;
  let parent = AggregateMessageOrigin::Parent;
  let here = AggregateMessageOrigin::Here;
  let retry = Some(Err(ProcessMessageError::Yield));
  let wake = *origin == here && message.starts_with(&WAKE);
  if !wake && *origin != parent {
    return None;
  }
  // Synthetic outer check only. No pricing claim for custody or queue writes.
  if meter.try_consume(CHECK).is_err() {
    return retry;
  }
  let stored = pending();
  let Some(class) = AssetRegistry::location_to_asset(Location::parent()) else {
    return retry;
  };
  if let Some(p) = &stored
    && (p.class != class || p.quote != trial.price)
  {
    return retry;
  }
  let Some(budget) = window.checked_add(&CHECK) else {
    return retry;
  };
  if wake {
    let Some(p) = stored.filter(|p| message == (WAKE, p.head).encode()) else {
      return Some(Err(ProcessMessageError::Unsupported));
    };
    // Never use wake bytes as a Parent program. The sole source is the sealed record.
    if recipient(&p.body).is_none_or(|who| crate::Actors::sovereign_index(&who).is_some()) {
      return retry;
    }
    let mut original_id = blake2_256(&p.body);
    let decision =
      parent_split::process::<TrialQuote>(&parent, &p.body, meter, &mut original_id, budget);
    if decision.queue_result() != Some(Ok(true)) {
      return retry;
    }
    storage::clear(KEY);
    *id = p.head.into();
    return Some(Ok(true));
  }
  let Some((stamp, body)) = message.split_at_checked(32) else {
    return retry;
  };
  let head = crate::Hash::from_slice(stamp);
  let Some((offer, principal)) = parent_split::split(body) else {
    return if stored.is_some() { retry } else { None };
  };
  let Some(who) = recipient(body) else {
    return retry;
  };
  let blocked =
    Assets::can_deposit(class, &who, principal, Provenance::Extant) == DepositConsequence::Blocked;
  // No Actor-dependent effects, sink aliases or new surplus tickets in this trial.
  if (stored.is_some() || blocked)
    && (who == sink() || crate::Actors::sovereign_index(&who).is_some() || offer > trial.price)
  {
    return retry;
  }
  if let Some(p) = &stored {
    let Some((fee, amount)) = parent_split::split(&p.body) else {
      return retry;
    };
    let Some(after) = offer.checked_add(principal) else {
      return retry;
    };
    if p.head == head
      || recipient(&p.body).is_none_or(|prior| prior == who)
      || !room(class, after, fee, amount, p.quote)
    {
      return retry;
    }
  }
  if blocked {
    if stored.is_some()
      || !room(class, 0, offer, principal, trial.price)
      || MessageQueue::footprint(here.clone()) != Default::default()
      || meter.try_consume(CHECK).is_err()
      || reserve_shortfall::<QueueWeights>(meter, budget, CHECK, COLLECTION, execution()).is_none()
    {
      return retry;
    }
    let Ok(body) = BoundedVec::try_from(body.to_vec()) else {
      return retry;
    };
    let record = Pending {
      head,
      class,
      quote: trial.price,
      body,
    };
    let token = (WAKE, head).encode();
    let Ok(token) = token.as_slice().try_into() else {
      return retry;
    };
    storage::set(KEY, &record.encode());
    MessageQueue::enqueue_message(token, here.clone());
    let queue = MessageQueue::footprint(here);
    if queue.storage.count != 1 || queue.ready_pages != 1 {
      return retry;
    }
    // Queue bookkeeping can advance only with the intact successor. Not a delivery.
    *id = head.into();
    return Some(Ok(false));
  }
  *id = blake2_256(body);
  parent_split::process::<TrialQuote>(&parent, body, meter, id, budget).queue_result()
}
