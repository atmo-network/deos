//! Native split trial. Carry only the missing inputs across the SDK's
//! conversion from typed DMP entries to queue slices in the same dispatch.
use super::{
  BoundedSlice, BoundedVec, Encode, Exact, HandleMessage, Hash, LastDmqMqcHead, Parent,
  RelayChainStateProof, Runtime, wk,
};
use crate::configs::{MaxInboundDownwardMessagesPerContext, xcm_config::admits_deferred};
use cumulus_primitives_parachain_inherent::MessageQueueChain;
use polkadot_sdk::{
  cumulus_pallet_parachain_system::parachain_inherent::{
    AbridgedInboundDownwardMessages, BasicParachainInherentData,
  },
  cumulus_primitives_core::InboundDownwardMessage,
  frame_support::{parameter_types, storage::unhashed},
  sp_runtime::transaction_validity::InvalidTransaction,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SplitAdmission {
  Unbound,
  ProofOnly,
  Preallocated,
}

parameter_types! {
  pub(crate) static BatchSplits: bool = false;
  pub(crate) static SplitPolicy: SplitAdmission = SplitAdmission::Unbound;
  pub(crate) static FilterSplitMint: bool = false;
  pub(crate) static ProtectRouterSplit: bool = false;
  pub(crate) static ProtectActorSplit: bool = false;
  pub(crate) static ProtectXcmSplit: bool = false;
  // When armed, refuse terminal deposit and report the fee visible before rollback.
  pub(crate) static RefusedSplitFee: Option<u128> = None;
}

// One fixed synthetic allocation. No replenishment or relay release.
pub(crate) const USE_KEY: &[u8] = b":test:parent-use";

#[derive(codec::Decode, Encode, Debug, PartialEq, Eq)]
pub(crate) enum SplitRight {
  Ready(Hash),
  Credited(Hash),
  Reserved,
}

pub(crate) fn fixed_body(body: &[u8]) -> bool {
  use crate::tests::production_block_replay::parent_dmp::{
    RELAY_SPLIT_PAYLOAD, ROUTER_SPLIT_TOPIC,
  };
  body.strip_suffix(&ROUTER_SPLIT_TOPIC[..])
    == Some(&RELAY_SPLIT_PAYLOAD[..RELAY_SPLIT_PAYLOAD.len() - 32])
}

pub(crate) fn right() -> Option<SplitRight> {
  use codec::DecodeAll;
  let raw = polkadot_sdk::sp_io::storage::get(USE_KEY)?;
  SplitRight::decode_all(&mut &raw[..]).ok()
}

const KEY: &[u8] = b":test:parent-batch";
type Heights = BoundedVec<u32, MaxInboundDownwardMessagesPerContext>;
type BodyLimit = <Parent as HandleMessage>::MaxMessageLen;

// Author only complete supported bodies. A later unsupported entry stays in
// the committed suffix. Never hide a bad head or an over-limit collection.
pub(in crate::configs) fn prefix(batch: &AbridgedInboundDownwardMessages) -> Option<usize> {
  let (full, tail) = batch.messages();
  if !BatchSplits::get()
    || full.len().saturating_add(tail.len()) > MaxInboundDownwardMessagesPerContext::get() as usize
  {
    return None;
  }
  full
    .iter() // deos-bypass: bounded-iter: checked full plus tail
    .position(|m| !admits_deferred(&m.msg))
    .filter(|&n| n > 0)
}

pub(in crate::configs) fn admits(batch: &AbridgedInboundDownwardMessages) -> bool {
  let (full, tail) = batch.messages();
  (tail.is_empty() || !full.is_empty()) && full.iter().all(|m| admits_deferred(&m.msg)) // deos-bypass: bounded-iter: validated DMP geometry
}

// Called only after checking the actual inherent's full and hashed geometry.
// Check the suffix too, but never hand its hashes to MessageQueue as deliveries.
pub(in crate::configs) fn prepare(
  data: &BasicParachainInherentData,
  batch: &AbridgedInboundDownwardMessages,
) -> Result<(), InvalidTransaction> {
  let (full, tail) = batch.messages();
  if unhashed::exists(KEY) {
    return Err(InvalidTransaction::BadMandatory);
  }
  let para = crate::ParachainInfo::parachain_id();
  let proof = RelayChainStateProof::new(
    para,
    data.validation_data.relay_parent_storage_root,
    data.relay_chain_state.clone(),
  )
  .map_err(|_| InvalidTransaction::BadMandatory)?;
  // The SDK treats proven absence as the empty initial chain.
  let absent = full.is_empty().then_some(Exact(Hash::default()));
  let Exact(expected) = proof
    .read_entry(&wk::dmq_mqc_head(para), absent)
    .map_err(|_| InvalidTransaction::BadMandatory)?;
  let start = LastDmqMqcHead::<Runtime>::get();
  let mut chain = start.clone();
  let mut heights = Heights::default();
  let grant = if !full.is_empty()
    && match SplitPolicy::get() {
      SplitAdmission::Unbound => false,
      SplitAdmission::ProofOnly => !unhashed::exists(USE_KEY),
      SplitAdmission::Preallocated => right() == Some(SplitRight::Reserved),
    } {
    let key = polkadot_sdk::frame_support::storage::storage_prefix(b"Dmp", b"SplitUse");
    proof
      .read_optional_entry::<Exact<Option<Hash>>>(&key)
      .map_err(|_| InvalidTransaction::BadMandatory)?
      .and_then(|Exact(link)| link)
  } else {
    None
  };
  let mut matched = None;
  for message in full {
    chain.extend_downward(message);
    if grant == Some(chain.head()) && fixed_body(&message.msg) {
      matched = Some(chain.head());
    }
    heights
      .try_push(message.sent_at)
      .map_err(|_| InvalidTransaction::BadMandatory)?;
  }
  for hash in tail {
    chain.extend_with_hashed_msg(hash);
  }
  if chain.head() != expected {
    return Err(InvalidTransaction::BadMandatory);
  }
  if let Some(link) = matched {
    unhashed::put(USE_KEY, &SplitRight::Ready(link));
  }
  if !heights.is_empty() {
    unhashed::put(KEY, &(start, heights));
  }
  Ok(())
}

pub(super) fn enqueue<'a>(mut messages: impl Iterator<Item = BoundedSlice<'a, u8, BodyLimit>>) {
  let (mut chain, heights): (MessageQueueChain, Heights) =
    unhashed::take(KEY).expect("prepared full Parent prefix"); // deos-bypass: panic-owner: test prepare/enqueue pairing
  let mut batch = Vec::with_capacity(heights.len());
  for sent_at in heights {
    let msg = messages
      .next()
      .expect("every admitted split fits the queue") // deos-bypass: panic-owner: test one body per height
      .to_vec();
    let input = InboundDownwardMessage { sent_at, msg };
    let mut stamped = chain.extend_downward(&input).head().encode();
    stamped.extend_from_slice(&input.msg);
    batch.push(stamped);
  }
  assert!(messages.next().is_none());
  assert_eq!(chain.head(), LastDmqMqcHead::<Runtime>::get().head());
  let bodies = batch.iter(); // deos-bypass: bounded-iter: one entry per bounded height
  Parent::handle_messages(bodies.map(|message| {
    BoundedSlice::try_from(message.as_slice()).expect("32-byte position and bounded split fit") // deos-bypass: panic-owner: test queue width
  }));
}
