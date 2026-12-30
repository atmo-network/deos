//! Native closed Relay profile. Keep notice custody, execution and acknowledgment separate.
mod drain;
#[cfg(not(feature = "runtime-benchmarks"))]
pub(crate) mod parent_batch;
#[cfg(not(feature = "runtime-benchmarks"))]
mod router;
#[cfg(not(feature = "runtime-benchmarks"))]
pub(crate) use router::{DeliveryProbeAccount, DeliveryProbeBalance, GuardSends, RefuseDelivery};
#[cfg(not(feature = "runtime-benchmarks"))]
mod execution;
use super::{RelayOrigin, unsigned::single_head::SingleHead};
use crate::{Hash, MessageQueue, Runtime};
use codec::{Decode, DecodeAll, Encode, Input};
use cumulus_pallet_parachain_system::PendingUpwardMessages;
pub(crate) use drain::TrialDrain;
#[cfg(not(feature = "runtime-benchmarks"))]
pub(crate) use execution::{DeferHead, ExecuteNotices};
use polkadot_sdk::{
  cumulus_pallet_parachain_system::{LastDmqMqcHead, OnSystemEvent, RelayChainStateProof},
  cumulus_primitives_core::{
    AbridgedHrmpChannel, ParaId, PersistedValidationData,
    relay_chain::{HrmpChannelId, well_known_keys as wk},
  },
  frame_support::{
    BoundedSlice, BoundedVec,
    traits::{ConstU32, EnqueueWithOrigin, HandleMessage},
    weights::Weight,
  },
  sp_io::storage,
  staging_xcm::{
    VersionedXcm,
    latest::{Instruction, Xcm},
  },
};

type Parent = EnqueueWithOrigin<MessageQueue, RelayOrigin>;
type Peers<T> = BoundedVec<T, ConstU32<4>>;
type Channel = (AbridgedHrmpChannel, u128, u128, Option<Hash>);

// RelayChainStateProof::read_entry uses Decode on an entry slice, not DecodeAll.
struct Exact<T>(T);
impl<T: Decode> Decode for Exact<T> {
  fn decode<I: Input>(input: &mut I) -> Result<Self, codec::Error> {
    let value = T::decode(input)?;
    if input.remaining_len()? != Some(0) {
      return Err("unconsumed relay entry".into());
    }
    Ok(Self(value))
  }
}

#[derive(Clone, Debug, Decode, Encode, PartialEq, Eq)]
pub(crate) struct Peer {
  pub recipient: ParaId,
  pub pending: Option<Hash>,
  pub ingested: bool,
  pub executed: bool,
  pub admitted: bool,
}

const KEY: &[u8] = b":test:closed-egress";

pub(crate) fn peers() -> Peers<Peer> {
  storage::get(KEY)
    .map(|raw| Peers::decode_all(&mut &raw[..]).expect("valid test state"))
    .unwrap_or_default()
}

fn save(rows: &Peers<Peer>) {
  if rows.is_empty() {
    storage::clear(KEY);
  } else {
    storage::set(KEY, &rows.encode());
  }
}

pub(crate) fn read_peers(
  sender: ParaId,
  proof: &RelayChainStateProof,
) -> Result<Peers<Peer>, &'static str> {
  let Exact(index) = proof
    .read_entry(
      &wk::hrmp_egress_channel_index(sender),
      Some(Exact(Peers::<ParaId>::default())),
    )
    .map_err(|_| "invalid egress index")?;
  let allowed_peers = match u32::from(sender) {
    1000 => 2000..=2003,
    _ => 1000..=1003,
  };
  if !index.windows(2).all(|pair| pair[0] < pair[1])
    || !index
      .iter()
      .all(|id| allowed_peers.contains(&u32::from(*id)))
  {
    return Err("invalid closed peers");
  }
  let mut rows = Peers::default();
  for recipient in index {
    let key = wk::hrmp_channels(HrmpChannelId { sender, recipient });
    let Exact((_, _, _, pending)) = proof
      .read_entry::<Exact<Channel>>(&key, None)
      .map_err(|_| "invalid indexed channel")?;
    rows
      .try_push(Peer {
        recipient,
        pending,
        ingested: false,
        executed: false,
        admitted: false,
      })
      .expect("one row per bounded peer");
  }
  Ok(rows)
}

fn acknowledgment(recipient: ParaId, head: Hash) -> Vec<u8> {
  (*b"DEOSHACK", u32::from(recipient), head).encode()
}

pub struct CloseBinding;

impl OnSystemEvent for CloseBinding {
  fn on_validation_data(_: &PersistedValidationData) {}
  fn on_validation_code_applied() {}

  fn on_relay_state_proof(proof: &RelayChainStateProof) -> Weight {
    if SingleHead::get() {
      let mut current = read_peers(crate::ParachainInfo::parachain_id(), proof)
        .expect("complete closed Relay channel proof");
      let previous = peers();
      if TrialDrain::get() {
        let retired = previous
          .iter()
          .filter_map(|old| old.pending.map(|head| (old.recipient, head)))
          .filter(|(recipient, head)| {
            !current
              .iter()
              .any(|row| row.recipient == *recipient && row.pending == Some(*head))
          })
          .map(|(recipient, head)| acknowledgment(recipient, head))
          .collect::<Vec<_>>();
        if !retired.is_empty() {
          let mut pending = PendingUpwardMessages::<Runtime>::get();
          let before = pending.len();
          pending.retain(|message| !retired.contains(message));
          if pending.len() != before {
            crate::tests::common::put_pending_upward(pending);
          }
        }
      }
      for row in &mut current {
        if let Some(old) = previous.iter().find(|old| {
          row.pending.is_some() && old.recipient == row.recipient && old.pending == row.pending
        }) {
          row.ingested = old.ingested;
          row.executed = old.executed;
          row.admitted = old.admitted;
        }
      }
      if current != previous {
        save(&current);
      }
    }
    // Diagnostic only; no price is inferred from this hook.
    Weight::zero()
  }
}

fn outbound_notice(mut body: &[u8]) -> Option<(u32, u32)> {
  let versioned = VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut body).ok()?;
  let Xcm(instructions) = Xcm::<()>::try_from(versioned).ok()?;
  let notice = match instructions.as_slice() {
    [one] | [one, Instruction::SetTopic(_)] => one,
    _ => return None,
  };
  match notice {
    Instruction::HrmpChannelClosing {
      initiator,
      sender,
      recipient,
    } if *sender == u32::from(crate::ParachainInfo::parachain_id()) => {
      Some((*initiator, *recipient))
    }
    _ => None,
  }
}

fn accept(body: &[u8]) -> bool {
  let Some((_, recipient)) = outbound_notice(body) else {
    return true;
  };
  let head = LastDmqMqcHead::<Runtime>::get().head();
  let mut rows = peers();
  let Some(row) = rows
    .iter_mut()
    .find(|p| p.recipient == recipient.into() && p.pending == Some(head))
  else {
    return false;
  };
  row.ingested = true;
  save(&rows);
  true
}

impl HandleMessage for CloseBinding {
  type MaxMessageLen = <Parent as HandleMessage>::MaxMessageLen;

  fn handle_message(message: BoundedSlice<u8, Self::MaxMessageLen>) {
    #[cfg(not(feature = "runtime-benchmarks"))]
    if parent_batch::BatchSplits::get() {
      return parent_batch::enqueue(core::iter::once(message));
    }
    if SingleHead::get() {
      if !accept(message.as_ref()) {
        return;
      }
      #[cfg(not(feature = "runtime-benchmarks"))]
      if ExecuteNotices::get() {
        // Private queue format for this experiment only. Stamp every parent item
        // locally so an ordinary incoming body cannot masquerade as an envelope.
        let mut local = LastDmqMqcHead::<Runtime>::get().head().encode();
        local.extend_from_slice(message.as_ref());
        return Parent::handle_message(
          BoundedSlice::try_from(local.as_slice()).expect("single-head bound plus 32 bytes fits"),
        );
      }
    }
    Parent::handle_message(message);
  }

  fn handle_messages<'a>(
    mut messages: impl Iterator<Item = BoundedSlice<'a, u8, Self::MaxMessageLen>>,
  ) {
    #[cfg(not(feature = "runtime-benchmarks"))]
    if parent_batch::BatchSplits::get() {
      return parent_batch::enqueue(messages);
    }
    if !SingleHead::get() {
      return Parent::handle_messages(messages);
    }
    if let Some(message) = messages.next() {
      assert!(
        messages.next().is_none(),
        "notice head requires a single full body"
      );
      Self::handle_message(message);
    }
  }

  fn sweep_queue() {
    Parent::sweep_queue();
  }
}
