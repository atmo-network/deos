//! Native research profile only. Never select admission policy from a block field.
use codec::{DecodeAll, Encode};
use cumulus_pallet_parachain_system::parachain_inherent::{
  AbridgedInboundDownwardMessages, InboundMessage, InboundMessagesData,
};
use polkadot_sdk::frame_support::parameter_types;

parameter_types! {
  pub(crate) static SingleHead: bool = false;
}

const MAX_ENTRIES: usize = 33;
const MAX_BODY: usize = 12_283;

/// The stock SDK already applied its cursor and split. Only shorten the full
/// prefix. The pre-existing hash suffix must follow the newly compressed links.
pub(crate) fn prepare(data: &mut InboundMessagesData) {
  let (full, hashes) = data.downward_messages.messages();
  if full.len() <= 1 {
    return;
  }
  let keep = if SingleHead::get() {
    // Leave inadmissible inputs intact for the shared guard.
    if full.len().saturating_add(hashes.len()) > MAX_ENTRIES
      || full
        .iter() // deos-bypass: bounded-iter: MAX_ENTRIES above
        .any(|m| !(1..=MAX_BODY).contains(&m.msg.len()))
    {
      return;
    }
    1
  } else {
    #[cfg(feature = "runtime-benchmarks")]
    return;
    #[cfg(not(feature = "runtime-benchmarks"))]
    match super::parent_batch::prefix(&data.downward_messages) {
      Some(n) => n,
      None => return,
    }
  };
  let tail = full[keep..]
    .iter()
    .map(InboundMessage::to_compressed)
    .chain(hashes.iter().cloned())
    .collect::<Vec<_>>();
  // SDK 0.34 exposes both slices without a constructor for an existing suffix.
  let bytes = (&full[..keep], tail).encode();
  data.downward_messages = AbridgedInboundDownwardMessages::decode_all(&mut &bytes[..])
    .expect("the SDK's two SCALE vectors must round-trip");
}

/// Check the actual call as received; never re-abridge a supplied block.
pub(crate) fn admits(data: &InboundMessagesData) -> bool {
  if !SingleHead::get() {
    return true;
  }
  let (full, hashes) = data.downward_messages.messages();
  match full {
    [] => hashes.is_empty(),
    [head] => hashes.len() < MAX_ENTRIES && (1..=MAX_BODY).contains(&head.msg.len()),
    _ => false,
  }
}
