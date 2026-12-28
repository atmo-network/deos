//! Test-only post-take admission; not a new-send barrier or Relay delivery receipt.
use super::{CloseBinding, ParaId, SingleHead, acknowledgment, peers, save};
use crate::{ParachainSystem, Runtime, XcmpQueue};
use codec::{DecodeAll, Encode};
use polkadot_sdk::{
  cumulus_pallet_parachain_system::PendingUpwardMessages,
  cumulus_primitives_core::XcmpMessageSource,
  frame_support::{parameter_types, storage::storage_prefix},
  sp_io::storage,
};

parameter_types! {
  pub(crate) static TrialDrain: bool = false;
}

// SDK 0.36 private status: recipient, state, signal, first, last, flags, queued bytes.
type Status = (ParaId, u8, bool, u16, u16, u32, u32);

impl XcmpMessageSource for CloseBinding {
  fn take_outbound_messages(
    maximum_channels: usize,
    excluded: &[ParaId],
  ) -> Vec<(ParaId, Vec<u8>)> {
    let output = XcmpQueue::take_outbound_messages(maximum_channels, excluded);
    if !SingleHead::get() || !TrialDrain::get() {
      return output;
    }
    let mut rows = peers();
    let key = storage_prefix(b"XcmpQueue", b"OutboundXcmpStatus");
    let status = storage::get(&key)
      .map(|raw| Vec::<Status>::decode_all(&mut &raw[..]).expect("SDK outbound status"))
      .unwrap_or_default();
    let mut changed = false;
    for row in &mut rows {
      let Some(head) = row.pending else { continue };
      if !row.executed
        || row.admitted
        || status
          .iter()
          .any(|&(id, _, signal, first, last, _, bytes)| {
            id == row.recipient && (signal || first != last || bytes != 0)
          })
      {
        continue;
      }
      let ack = acknowledgment(row.recipient, head);
      let pending = PendingUpwardMessages::<Runtime>::get();
      // Both counts use a one-byte compact prefix within this profile.
      if pending.len() < 8
        && pending.encoded_size() + ack.encoded_size() <= 4096
        && ParachainSystem::send_upward_message(ack).is_ok()
      {
        row.admitted = true;
        changed = true;
      }
    }
    if changed {
      save(&rows);
    }
    output
  }
}
