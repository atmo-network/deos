//! Native split trials only. One retained instruction, one local wakeup.
//! No reserve instruction executes until the original split can settle atomically.
use super::*;
use crate::configs::{
  close_binding::parent_batch::{
    SplitAdmission, SplitPolicy, SplitRight, USE_KEY, fixed_body, right,
  },
  parent_service::reserve_shortfall,
};
use codec::{Decode, DecodeAll};
use frame_support::{
  BoundedVec,
  traits::tokens::{DepositConsequence, Provenance},
};
use parent_split::{CHECK, COLLECTION, QueueWeights, execution};
use polkadot_sdk::sp_io::{hashing::blake2_256, storage};

const KEY: &[u8] = b":test:deferred-parent";
const WAKE: [u8; 8] = *b"DMPRETRY";
const MAX_DEFERRED_BODY: u32 = 256;
const PARENT_CLASS: u32 = 0xFC77_8080;

#[derive(Encode, Decode)]
struct Pending {
  head: crate::Hash,
  class: u32,
  quote: Balance,
  body: BoundedVec<u8, ConstU32<MAX_DEFERRED_BODY>>,
}

// Opt-in fixed-use trial. Admit the entire independent issue against one physical ledger.
pub(in crate::configs) fn admit_independent_mint(
  asset: primitives::AssetKind,
  distribution: impl FnOnce() -> Result<Balance, polkadot_sdk::sp_runtime::DispatchError>,
) -> Result<(), polkadot_sdk::sp_runtime::DispatchError> {
  use polkadot_sdk::sp_runtime::DispatchError::{Corruption, Exhausted};
  use primitives::AssetKind;

  let class = PARENT_CLASS;
  if asset.ledger_key() != AssetKind::Foreign(class).ledger_key() {
    return Ok(());
  }
  if SplitPolicy::get() == SplitAdmission::Unbound
    || AssetRegistry::location_to_asset(Location::parent()) != Some(class)
  {
    return Err(Corruption);
  }
  let right = right().ok_or(Corruption)?;
  if let Some(raw) = storage::get(KEY) {
    let p = Pending::decode_all(&mut &raw[..]).map_err(|_| Corruption)?;
    if right != SplitRight::Ready(p.head) || p.class != class || !fixed_body(&p.body) {
      return Err(Corruption);
    }
  }
  if matches!(right, SplitRight::Credited(_)) {
    return Ok(());
  }
  let available = spare_room()?;
  if distribution()? > available {
    return Err(Exhausted);
  }
  Ok(())
}

fn spare_room() -> Result<Balance, polkadot_sdk::sp_runtime::DispatchError> {
  use crate::tests::production_block_replay::parent_dmp::RELAY_SPLIT_PAYLOAD;
  use polkadot_sdk::sp_runtime::DispatchError::{Corruption, Exhausted};
  let (fee, principal, _) = parent_split::split(&RELAY_SPLIT_PAYLOAD).ok_or(Corruption)?;
  let reserved = fee.checked_add(principal).ok_or(Corruption)?;
  Balance::MAX
    .checked_sub(Assets::total_issuance(PARENT_CLASS))
    .and_then(|room| room.checked_sub(reserved))
    .ok_or(Exhausted)
}

// One synthetic opening allocation, never replenished by a missing proof or a timeout.
pub(crate) fn reserve_parent_split() -> polkadot_sdk::sp_runtime::DispatchResult {
  use polkadot_sdk::sp_runtime::DispatchError::Corruption;
  if SplitPolicy::get() != SplitAdmission::Preallocated
    || System::block_number() != 0
    || storage::exists(USE_KEY)
    || storage::exists(KEY)
    || AssetRegistry::location_to_asset(Location::parent()) != Some(PARENT_CLASS)
    || AssetRegistry::asset_to_location(PARENT_CLASS) != Some(Location::parent())
    || !Assets::asset_exists(PARENT_CLASS)
  {
    return Err(Corruption);
  }
  spare_room()?;
  storage::set(USE_KEY, &SplitRight::Reserved.encode());
  Ok(())
}

pub(in crate::configs) fn admit_xcm_issue(what: &Asset) -> Result<(), XcmError> {
  use crate::configs::close_binding::parent_batch::ProtectXcmSplit;
  if !ProtectXcmSplit::get() {
    return Ok(());
  }
  let resolved = ActorAwareAssetTransactor::to_asset_kind_and_amount(what);
  if queue::parent_amount(what).is_some()
    && !matches!(resolved, Some((AssetKind::Foreign(PARENT_CLASS), _)))
  {
    return Err(XcmError::NotDepositable);
  }
  if let Some((asset, amount)) = resolved
    && amount > 0
  {
    admit_independent_mint(asset, || Ok(amount)).map_err(|_| XcmError::NotDepositable)?;
  }
  Ok(())
}

fn pending() -> Option<Pending> {
  storage::get(KEY).map(|raw| Pending::decode_all(&mut &raw[..]).expect("valid deferred split"))
}

pub(crate) fn retained() -> Option<(crate::Hash, u32, Vec<u8>)> {
  pending().map(|p| (p.head, p.class, p.body.into_inner()))
}

// This adapter has no surplus settlement owner. Keep its three accounts distinct
// even on the first attempt, before there is any deferred record.
fn supported(offer: Balance, principal: Balance, who: &AccountId, price: Balance) -> bool {
  offer <= price
    && offer.checked_add(principal).is_some()
    && *who != sink()
    && *who != crate::configs::fixture_trap_account()
}

pub(in crate::configs) fn admits_deferred(body: &[u8]) -> bool {
  body.len() <= MAX_DEFERRED_BODY as usize
    && TRIAL.get().is_some_and(|trial| {
      trial.window.is_some()
        && parent_split::split(body)
          .is_some_and(|(offer, principal, who)| supported(offer, principal, &who, trial.price))
    })
}

// Admission must leave room to issue both legs once. Delivery of an already
// issued credit, including fee revenue, does not require more issuance room.
fn room(class: u32, after: Balance, offer: Balance, principal: Balance) -> bool {
  (Balance::MAX - Assets::total_issuance(class))
    .checked_sub(after)
    .and_then(|left| left.checked_sub(offer))
    .is_some_and(|left| left >= principal)
}

fn authorized(head: crate::Hash, class: u32, body: &[u8]) -> bool {
  SplitPolicy::get() == SplitAdmission::Unbound
    || (class == PARENT_CLASS
      && ForeignClassLookup::location_to_asset(Location::parent()) == Some(class)
      && fixed_body(body)
      && right() == Some(SplitRight::Ready(head)))
}

fn credited(head: crate::Hash) {
  if SplitPolicy::get() != SplitAdmission::Unbound {
    storage::set(USE_KEY, &SplitRight::Credited(head).encode());
  }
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
  // Both callers verify the stamped right before selecting the closed executor.
  // An unbound trial always uses ordinary admission, even for identical bytes.
  let settle = |body: &[u8], meter: &mut WeightMeter, id: &mut XcmHash| {
    if SplitPolicy::get() == SplitAdmission::Unbound {
      return parent_split::process::<TrialQuote>(&parent, body, meter, id, budget);
    }
    struct ReservedLegs;
    impl TransactAsset for ReservedLegs {
      fn mint_asset(what: &Asset, context: &XcmContext) -> Result<AssetsInHolding, XcmError> {
        ActorAwareAssetTransactor::mint_exact(what, context, || Ok(()))
      }

      fn deposit_asset(
        what: AssetsInHolding,
        who: &Location,
        context: Option<&XcmContext>,
      ) -> Result<(), (AssetsInHolding, XcmError)> {
        use crate::configs::close_binding::parent_batch::RefusedSplitFee;
        if RefusedSplitFee::get().is_some() {
          let class = AssetRegistry::location_to_asset(Location::parent()).unwrap();
          RefusedSplitFee::set(Some(Assets::balance(class, &sink())));
          return Err((what, XcmError::NotDepositable));
        }
        ActorAwareAssetTransactor::deposit_asset(what, who, context)
      }
    }
    parent_split::process_with::<TrialQuote, ReservedLegs>(&parent, body, meter, id, budget)
  };
  if wake {
    let Some(p) = stored.filter(|p| message == (WAKE, p.head).encode()) else {
      return Some(Err(ProcessMessageError::Unsupported));
    };
    // Never use wake bytes as a Parent program. The sole source is the sealed record.
    if !authorized(p.head, class, &p.body)
      || parent_split::split(&p.body)
        .is_none_or(|(_, _, who)| crate::Actors::sovereign_index(&who).is_some())
    {
      return retry;
    }
    let mut original_id = blake2_256(&p.body);
    let decision = settle(&p.body, meter, &mut original_id);
    if decision.queue_result() != Some(Ok(true)) {
      return retry;
    }
    credited(p.head);
    storage::clear(KEY);
    *id = p.head.into();
    return Some(Ok(true));
  }
  let Some((stamp, body)) = message.split_at_checked(32) else {
    return retry;
  };
  let head = crate::Hash::from_slice(stamp);
  // Inject a retry at one Parent position, not a grant check or a wakeup rule.
  if !authorized(head, class, body) || crate::configs::close_binding::DeferHead::get() == Some(head)
  {
    return retry;
  }
  let Some((offer, principal, who)) = parent_split::split(body) else {
    return if stored.is_some() { retry } else { None };
  };
  if !supported(offer, principal, &who, trial.price)
    || crate::Actors::sovereign_index(&who).is_some()
  {
    return retry;
  }
  let blocked =
    Assets::can_deposit(class, &who, principal, Provenance::Extant) == DepositConsequence::Blocked;
  if let Some(p) = &stored {
    let Some((fee, amount, prior)) = parent_split::split(&p.body) else {
      return retry;
    };
    let Some(after) = offer.checked_add(principal) else {
      return retry;
    };
    if p.head == head || prior == who || !room(class, after, fee, amount) {
      return retry;
    }
  }
  if blocked {
    if stored.is_some()
      || !room(class, 0, offer, principal)
      || MessageQueue::footprint(here.clone()) != Default::default()
      || meter.try_consume(CHECK).is_err()
    {
      return retry;
    }
    // Keep the full synthetic debit for a handoff. Only a short offer
    // needs the additional window check, as on immediate delivery and wake.
    let admitted = if offer < trial.price {
      reserve_shortfall::<QueueWeights>(meter, budget, CHECK, COLLECTION, execution()).is_some()
    } else {
      meter.try_consume(COLLECTION + execution()).is_ok()
    };
    if !admitted {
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
  let result = settle(body, meter, id).queue_result();
  if result == Some(Ok(true)) {
    credited(head);
    // The XCM topic can repeat. Queue retirement identifies the local occurrence.
    *id = head.into();
  }
  result
}
