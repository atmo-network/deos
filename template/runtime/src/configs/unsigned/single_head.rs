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
  if !SingleHead::get() {
    return;
  }
  let (full, hashes) = data.downward_messages.messages();
  if full.len() <= 1 || full.len().saturating_add(hashes.len()) > MAX_ENTRIES {
    return;
  }
  // Leave inadmissible inputs intact for the shared guard, never truncate them.
  if full.iter().any(|m| !(1..=MAX_BODY).contains(&m.msg.len())) {
    return;
  }
  let tail = full[1..]
    .iter()
    .map(InboundMessage::to_compressed)
    .chain(hashes.iter().cloned())
    .collect::<Vec<_>>();
  // SDK 0.33 exposes the two slices, but no constructor accepting an existing suffix.
  let bytes = (&full[..1], tail).encode();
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
