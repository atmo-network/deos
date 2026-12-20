//! Examine item outcomes inside the simulation; a dry-run root comparison alone cannot show rollback.
use super::sdk::{EMITS_OPEN_STEPS, NOTIFICATION_NOT_QUEUED};
use super::storage_trace as request_reads;
use codec::{Compact, Decode, DecodeAll, Encode};
use polkadot_primitives::{Header, HrmpChannelId, Id};
use sp_core::storage::StateVersion;
use sp_io::TestExternalities;
use sp_runtime::{DispatchError, ExtrinsicInclusionMode};
use xcm::{latest::prelude::*, VersionedLocation, VersionedXcm};
use xcm_runtime_apis::dry_run::{CallDryRunEffects, Error};

// Partial event projection: fail decoding rather than silently skipping an unexpected event.
#[derive(Debug, Decode, PartialEq)]
enum RelayEvent {
  #[codec(index = 24)]
  Utility(Item),
  #[codec(index = 60)]
  Hrmp(ChannelEvent),
}
#[derive(Debug, Decode, PartialEq)]
enum ChannelEvent {
  #[codec(index = 0)]
  Requested(Id, Id, u32, u32),
  #[codec(index = 1)]
  Canceled(Id, HrmpChannelId),
  #[codec(index = 2)]
  Accepted(Id, Id),
  #[codec(index = 3)]
  Closed(Id, HrmpChannelId),
  #[codec(index = 4)]
  ForceOpened(Id, Id, u32, u32),
  #[codec(index = 5)]
  SystemOpened(Id, Id, u32, u32),
  #[codec(index = 6)]
  DepositsUpdated(Id, Id),
}
#[derive(Debug, Decode, PartialEq)]
enum Item {
  #[codec(index = 2)]
  CompletedWithErrors,
  #[codec(index = 3)]
  Completed,
  #[codec(index = 4)]
  Failed(DispatchError),
  #[codec(index = 5)]
  DispatchedAs(Result<(), DispatchError>),
}

fn initialize(
  state: &mut TestExternalities,
  call: impl FnOnce(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  // FRAME omits events at genesis. Initialize once so the simulation exposes inner errors.
  let parent = super::scheduling::genesis_header(state);
  let header = Header {
    number: 1,
    parent_hash: parent.hash(),
    ..parent
  };
  let reply = call(state, "Core_initialize_block", &header.encode());
  assert_eq!(
    ExtrinsicInclusionMode::decode_all(&mut &reply[..]).unwrap(),
    ExtrinsicInclusionMode::AllExtrinsics
  );
}

fn hrmp_failure(code: u8) -> RelayEvent {
  RelayEvent::Utility(Item::Failed(DispatchError::Module(
    sp_runtime::ModuleError {
      index: 60,
      error: [code, 0, 0, 0],
      message: None,
    },
  )))
}

fn notification_refusal() -> RelayEvent {
  hrmp_failure(NOTIFICATION_NOT_QUEUED)
}

// Prefixes are constructed inside the batch, after DryRunApi's initial queue clearing.
fn fill(args: &mut Vec<u8>, depth: u8) -> Vec<VersionedXcm<()>> {
  (0..depth)
    .map(|tag| {
      let msg = VersionedXcm::from(Xcm::<()>(vec![SetTopic([tag; 32])]));
      ([250u8, 4], 2000u32, &msg).encode_to(args);
      msg
    })
    .collect()
}

// The immediate deposit provider finishes both steps before the wrapper's event.
fn open_steps(events: &mut Vec<RelayEvent>, sender: Id, peer: Id, capacity: u32, size: u32) {
  if EMITS_OPEN_STEPS {
    events.extend([
      RelayEvent::Hrmp(ChannelEvent::Requested(sender, peer, capacity, size)),
      RelayEvent::Hrmp(ChannelEvent::Accepted(sender, peer)),
    ]);
  }
}

pub(super) fn compound(
  state: &mut TestExternalities,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  initialize(state, &call);
  let root = |s: &mut TestExternalities| s.execute_with(|| sp_io::storage::root(StateVersion::V1));
  let before = root(state);
  let sender = 2000u32;
  let peer = 1000u32;
  let location = |id| VersionedLocation::from(Location::new(0, [Parachain(id)]));
  for depth in [32u8, 33] {
    // Utility::force_batch keeps successful items. Populate the DMQ *after* dry-run queue clearing;
    // then call the same compound wrapper twice without clearing anything between attempts.
    let mut args = ([0u8, 0, 24, 4], Compact(u32::from(depth) + 2)).encode();
    let mut controlled = fill(&mut args, depth);
    let establish = ([250u8, 5], sender, peer, 8u32, 65536u32);
    establish.encode_to(&mut args);
    establish.encode_to(&mut args);
    xcm::latest::VERSION.encode_to(&mut args);
    let response = call(state, "DryRunApi_dry_run_call", &args);
    let effects = Result::<CallDryRunEffects<RelayEvent>, Error>::decode_all(&mut &response[..])
      .unwrap()
      .unwrap();
    // Batch success is not success of its children.
    effects.execution_result.unwrap();
    assert!(effects.local_xcm.is_none());
    use RelayEvent::{Hrmp, Utility};
    let mut events: Vec<_> = (0..depth).map(|_| Utility(Item::Completed)).collect();
    let mut expected = Vec::new();
    if depth == 32 {
      let (from, to) = (Id::from(sender), Id::from(peer));
      open_steps(&mut events, from, to, 8, 65536);
      if EMITS_OPEN_STEPS {
        events.push(Hrmp(ChannelEvent::ForceOpened(from, to, 8, 65536)));
      }
      events.extend([Utility(Item::Completed), hrmp_failure(7)]); // Duplicate request.
      let open = HrmpNewChannelOpenRequest {
        sender,
        max_capacity: 8,
        max_message_size: 65536,
      };
      expected.push((location(peer), vec![VersionedXcm::from(Xcm(vec![open]))]));
      controlled.push(VersionedXcm::from(Xcm(vec![HrmpChannelAccepted {
        recipient: peer,
      }])));
    } else {
      // Both accepts fail; a leaked open request would reject the duplicate differently.
      events.extend([notification_refusal(), notification_refusal()]);
    }
    events.push(Utility(Item::CompletedWithErrors));
    assert_eq!(effects.emitted_events, events);
    expected.push((location(sender), controlled));
    assert_eq!(effects.forwarded_xcms, expected);
    assert_eq!(root(state), before);
    println!(
      "compound HRMP: depth={depth}; exact item outcomes and both forwarded histories matched"
    );
    replacement(depth, |input| call(state, "DryRunApi_dry_run_call", input));
    assert_eq!(root(state), before);
  }
}

// The final owner cancellation reads the persisted-in-batch request after the manager returns.
// Report its complete SCALE row, not just the error or a digest of a rolled-back dry-run.
fn replacement(depth: u8, dry_run: impl FnOnce(&[u8]) -> Vec<u8>) {
  use sp_io::hashing::{twox_128, twox_64};
  use RelayEvent::{Hrmp, Utility};
  let sender = Id::from(2000);
  let peer = Id::from(1000);
  let channel = HrmpChannelId {
    sender,
    recipient: peer,
  };
  let loc = |para: Id| VersionedLocation::from(Location::new(0, [Parachain(para.into())]));
  // Simulated Root batch; dispatch_as_fallible preserves the inner para-origin call's error.
  let mut args = ([0u8, 0, 24, 4], Compact(u32::from(depth) + 3)).encode();
  ([24u8, 7, 50, 0], sender, [60u8, 0], peer, 2u32, 64u32).encode_to(&mut args);
  let mut events = vec![
    Hrmp(ChannelEvent::Requested(sender, peer, 2, 64)),
    Utility(Item::DispatchedAs(Ok(()))),
    Utility(Item::Completed),
  ];
  let mut notices = vec![];
  let notice = |capacity, size| {
    VersionedXcm::from(Xcm::<()>(vec![HrmpNewChannelOpenRequest {
      sender: sender.into(),
      max_capacity: capacity,
      max_message_size: size,
    }]))
  };
  notices.push(notice(2, 64));
  let mut controlled = fill(&mut args, depth);
  events.extend((0..depth).map(|_| Utility(Item::Completed)));
  ([60u8, 7], sender, peer, 8u32, 1024u32).encode_to(&mut args);
  ([24u8, 7, 50, 0], sender, [60u8, 6], &channel, 1u32).encode_to(&mut args);
  xcm::latest::VERSION.encode_to(&mut args);
  let key = [
    &twox_128(b"Hrmp")[..],
    &twox_128(b"HrmpOpenChannelRequests"),
    &twox_64(&channel.encode()),
    &channel.encode(),
  ]
  .concat();
  let (response, reads) = request_reads::observe(&key, || dry_run(&args));
  let effects = Result::<CallDryRunEffects<RelayEvent>, Error>::decode_all(&mut &response[..])
    .unwrap()
    .unwrap();
  effects.execution_result.unwrap();
  assert!(effects.local_xcm.is_none());
  // Option<HrmpOpenChannelRequest>: confirmed, age, deposit, max size, capacity and total size.
  let row = |confirmed: bool, size: u32, capacity: u32| {
    Some((confirmed, 0u32, 0u128, size, capacity, 8192u32)).encode()
  };
  let replacement = row(false, 1024, 8);
  let restored = row(false, 64, 2);
  assert!(
    reads.contains(&restored) && reads.contains(&replacement),
    "expected reads of both terms: {reads:?}"
  );
  if depth == 33 {
    events.extend([
      notification_refusal(),
      Hrmp(ChannelEvent::Canceled(sender, channel)),
      Utility(Item::DispatchedAs(Ok(()))),
      Utility(Item::Completed),
    ]);
    assert_eq!(
      reads.last(),
      Some(&restored),
      "cancel must read the original unconfirmed row after refusal"
    );
  } else {
    open_steps(&mut events, sender, peer, 8, 1024);
    events.extend([
      Hrmp(ChannelEvent::ForceOpened(sender, peer, 8, 1024)),
      Utility(Item::Completed),
      hrmp_failure(17),
    ]);
    assert_eq!(
      reads.last(),
      Some(&row(true, 1024, 8)),
      "cancel must find the confirmed replacement"
    );
    notices.push(notice(8, 1024));
    controlled.push(VersionedXcm::from(Xcm(vec![HrmpChannelAccepted {
      recipient: peer.into(),
    }])));
  }
  events.push(Utility(Item::CompletedWithErrors));
  assert_eq!(effects.emitted_events, events);
  assert_eq!(
    effects.forwarded_xcms,
    [(loc(peer), notices), (loc(sender), controlled)]
  );
  println!("forced replacement: depth={depth}; request read by owner cancellation, events and both DMQs matched");
}

// Compare close processing on one genesis-opened channel. Do not equate an accepted
// close request with removal of the channel, or outer dry-run rollback with item rollback.
pub(super) fn close(
  state: &mut TestExternalities,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  use RelayEvent::{Hrmp, Utility};
  initialize(state, &call);
  let root = |s: &mut TestExternalities| s.execute_with(|| sp_io::storage::root(StateVersion::V1));
  let before = root(state);
  let sender = Id::from(2000);
  let peer = Id::from(1000);
  let channel = HrmpChannelId {
    sender,
    recipient: peer,
  };
  let key = polkadot_primitives::well_known_keys::hrmp_channels(channel.clone());
  let row = state.execute_with(|| sp_io::storage::get(&key).expect("preopened channel"));
  // SDK Get trace returns the presence tag followed by the raw stored value.
  let present = [&[1u8][..], &row[..]].concat();
  let absent = [0u8];
  for depth in [32u8, 33] {
    let fits = depth == 32;
    let mut args = ([0u8, 0, 24, 4], Compact(u32::from(depth) + 6)).encode();
    let mut messages = fill(&mut args, depth);
    let mut events: Vec<_> = (0..depth).map(|_| Utility(Item::Completed)).collect();
    let close = ([24u8, 7, 50, 0], peer, [60u8, 2], &channel);
    close.encode_to(&mut args);
    close.encode_to(&mut args);
    ([60u8, 5], 0u32).encode_to(&mut args); // count the pending closes before removal
    ([60u8, 5], 1u32).encode_to(&mut args); // actually process any surviving request
    ([24u8, 7, 0, 1], [9u8; 32], [60u8, 9], sender, peer).encode_to(&mut args); // probe the channel
    close.encode_to(&mut args);
    xcm::latest::VERSION.encode_to(&mut args);
    if fits {
      events.extend([
        Hrmp(ChannelEvent::Closed(peer, channel.clone())),
        Utility(Item::DispatchedAs(Ok(()))),
        Utility(Item::Completed),
        hrmp_failure(14),
        hrmp_failure(18),
        Utility(Item::Completed),
        hrmp_failure(16),
        hrmp_failure(13),
      ]);
      messages.push(VersionedXcm::from(Xcm(vec![HrmpChannelClosing {
        initiator: peer.into(),
        sender: sender.into(),
        recipient: peer.into(),
      }])));
    } else {
      events.extend([
        notification_refusal(),
        notification_refusal(),
        Utility(Item::Completed),
        Utility(Item::Completed),
        Hrmp(ChannelEvent::DepositsUpdated(sender, peer)),
        Utility(Item::DispatchedAs(Ok(()))),
        Utility(Item::Completed),
        notification_refusal(),
      ]);
    }
    events.push(Utility(Item::CompletedWithErrors));
    let (reply, reads) =
      request_reads::observe(&key, || call(state, "DryRunApi_dry_run_call", &args));
    let effects = Result::<CallDryRunEffects<RelayEvent>, Error>::decode_all(&mut &reply[..])
      .unwrap()
      .unwrap();
    effects.execution_result.unwrap();
    assert!(effects.local_xcm.is_none());
    assert_eq!(effects.emitted_events, events);
    let dest = VersionedLocation::from(Location::new(0, [Parachain(sender.into())]));
    assert_eq!(effects.forwarded_xcms, [(dest, messages)]);
    assert_eq!(reads.first(), Some(&present));
    assert_eq!(
      reads.last().map(Vec::as_slice),
      Some(if fits { &absent[..] } else { &present[..] })
    );
    assert_eq!(root(state), before);
    println!("HRMP close: depth={depth}, removed={fits}; notification, process witnesses and final channel read matched");
  }
}

// This unrelated open observes discovery demand after all subject calls have returned.
fn discovery_probe(
  args: &mut Vec<u8>,
  events: &mut Vec<RelayEvent>,
) -> (VersionedLocation, Vec<VersionedXcm<()>>) {
  use RelayEvent::{Hrmp, Utility};
  let probe = Id::from(2001);
  let target = Id::from(1001);
  ([24u8, 7, 50, 0], probe, [60u8, 0], target, 2u32, 64u32).encode_to(args);
  events.extend([
    Hrmp(ChannelEvent::Requested(probe, target, 2, 64)),
    Utility(Item::DispatchedAs(Ok(()))),
    Utility(Item::Completed),
    Utility(Item::CompletedWithErrors),
  ]);
  (
    Location::new(0, [Parachain(target.into())]).into(),
    vec![VersionedXcm::from(Xcm(vec![HrmpNewChannelOpenRequest {
      sender: probe.into(),
      max_capacity: 2,
      max_message_size: 64,
    }]))],
  )
}

fn direct_notifications(discovery: &[u8], mut dry_run: impl FnMut(&[u8]) -> Vec<u8>) {
  use RelayEvent::{Hrmp, Utility};
  let dest = Id::from(2000);
  let peer = Id::from(1000);
  let loc = |para: Id| VersionedLocation::from(Location::new(0, [Parachain(para.into())]));
  for accept in [false, true] {
    let (sender, recipient) = if accept { (dest, peer) } else { (peer, dest) };
    let channel = HrmpChannelId { sender, recipient };
    let open = (
      [24u8, 7, 50, 0],
      sender,
      [60u8, 0],
      recipient,
      8u32,
      65536u32,
    );
    let open_notice = VersionedXcm::from(Xcm(vec![HrmpNewChannelOpenRequest {
      sender: sender.into(),
      max_capacity: 8,
      max_message_size: 65536,
    }]));
    for depth in [32u8, 33] {
      let fits = depth == 32;
      let mut args = (
        [0u8, 0, 24, 4],
        Compact(u32::from(depth) + 4 + u32::from(accept)),
      )
        .encode();
      let mut events = vec![];
      let mut demand = vec![];
      let mut forwarded = vec![];
      if accept {
        open.encode_to(&mut args);
        events.extend([
          Hrmp(ChannelEvent::Requested(sender, recipient, 8, 65536)),
          Utility(Item::DispatchedAs(Ok(()))),
          Utility(Item::Completed),
        ]);
        demand.push((loc(peer), 1u32));
        forwarded.push((loc(peer), vec![open_notice.clone()]));
      }
      let mut controlled = fill(&mut args, depth);
      events.extend((0..depth).map(|_| Utility(Item::Completed)));
      for _ in 0..2 {
        if accept {
          ([24u8, 7, 50, 0], recipient, [60u8, 1], sender).encode_to(&mut args);
        } else {
          open.encode_to(&mut args);
        }
      }
      if fits {
        events.extend([
          Hrmp(if accept {
            ChannelEvent::Accepted(sender, recipient)
          } else {
            ChannelEvent::Requested(sender, recipient, 8, 65536)
          }),
          Utility(Item::DispatchedAs(Ok(()))),
          Utility(Item::Completed),
          hrmp_failure(if accept { 10 } else { 7 }),
        ]);
        controlled.push(if accept {
          VersionedXcm::from(Xcm(vec![HrmpChannelAccepted {
            recipient: recipient.into(),
          }]))
        } else {
          open_notice.clone()
        });
        demand.push((loc(dest), 1u32));
      } else {
        events.extend([notification_refusal(), notification_refusal()]);
      }
      // Sender cancellation distinguishes absent, outstanding and confirmed requests.
      ([24u8, 7, 50, 0], sender, [60u8, 6], &channel, 1u32).encode_to(&mut args);
      if fits != accept {
        events.extend([
          Hrmp(ChannelEvent::Canceled(sender, channel.clone())),
          Utility(Item::DispatchedAs(Ok(()))),
          Utility(Item::Completed),
        ]);
      } else {
        events.push(hrmp_failure(if accept { 17 } else { 16 }));
      }
      forwarded.push(discovery_probe(&mut args, &mut events));
      forwarded.push((loc(dest), controlled));
      xcm::latest::VERSION.encode_to(&mut args);
      let (reply, reads) = request_reads::observe(discovery, || dry_run(&args));
      let effects = Result::<CallDryRunEffects<RelayEvent>, Error>::decode_all(&mut &reply[..])
        .unwrap()
        .unwrap();
      effects.execution_result.unwrap();
      assert!(effects.local_xcm.is_none());
      assert_eq!(effects.emitted_events, events);
      assert_eq!(effects.forwarded_xcms, forwarded);
      assert_eq!(reads.last(), Some(&Some(demand).encode()));
      println!("direct HRMP: accept={accept}, depth={depth}; request outcome, complete histories and discovery demand matched");
    }
  }
}

pub(super) fn unknown_versions(
  state: &mut TestExternalities,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  use sp_io::hashing::twox_128;
  use RelayEvent::{Hrmp, Utility};
  initialize(state, &call);
  let root = |s: &mut TestExternalities| s.execute_with(|| sp_io::storage::root(StateVersion::V1));
  let before = root(state);
  let sender = Id::from(2000);
  let peer = Id::from(1000);
  let loc = |para: Id| VersionedLocation::from(Location::new(0, [Parachain(para.into())]));
  let discovery = [
    &twox_128(b"XcmPallet")[..],
    &twox_128(b"VersionDiscoveryQueue"),
  ]
  .concat();
  direct_notifications(&discovery, |args| {
    let result = call(state, "DryRunApi_dry_run_call", args);
    assert_eq!(root(state), before);
    result
  });
  let open = |sender: Id, capacity, size| {
    VersionedXcm::from(Xcm::<()>(vec![HrmpNewChannelOpenRequest {
      sender: sender.into(),
      max_capacity: capacity,
      max_message_size: size,
    }]))
  };
  let accept = |recipient: Id| {
    VersionedXcm::from(Xcm::<()>(vec![HrmpChannelAccepted {
      recipient: recipient.into(),
    }]))
  };
  // Rococo gives system channels 100% of the fixture's configured HRMP limits.
  let (cap, size) = (8u32, 1u32 << 20);
  for depth in [31u8, 32] {
    let fits = depth == 31;
    let mut args = ([0u8, 0, 24, 4], Compact(u32::from(depth) + 6)).encode();
    let mut controlled = fill(&mut args, depth);
    let mut events: Vec<_> = (0..depth).map(|_| Utility(Item::Completed)).collect();
    let establish = ([24u8, 7, 50, 0], sender, [60u8, 10], peer);
    establish.encode_to(&mut args);
    establish.encode_to(&mut args);
    if fits {
      open_steps(&mut events, sender, peer, cap, size);
      open_steps(&mut events, peer, sender, cap, size);
      events.extend([
        Hrmp(ChannelEvent::SystemOpened(sender, peer, cap, size)),
        Hrmp(ChannelEvent::SystemOpened(peer, sender, cap, size)),
        Utility(Item::DispatchedAs(Ok(()))),
        Utility(Item::Completed),
        hrmp_failure(7),
      ]);
    } else {
      events.extend([notification_refusal(), notification_refusal()]);
    }
    // A zero witness must suffice after refusal; process both confirmed requests after success.
    ([60u8, 4], if fits { 2u32 } else { 0u32 }).encode_to(&mut args);
    events.push(Utility(Item::Completed));
    for (from, to) in [(sender, peer), (peer, sender)] {
      // Permissionless deposit check on the simulated signed origin. Both deposits are zero.
      ([24u8, 7, 0, 1], [9u8; 32], [60u8, 9], from, to).encode_to(&mut args);
      if fits {
        events.extend([
          Hrmp(ChannelEvent::DepositsUpdated(from, to)),
          Utility(Item::DispatchedAs(Ok(()))),
          Utility(Item::Completed),
        ]);
      } else {
        events.push(hrmp_failure(16));
      }
    }
    let probe_notice = discovery_probe(&mut args, &mut events);
    xcm::latest::VERSION.encode_to(&mut args);
    let (reply, reads) =
      request_reads::observe(&discovery, || call(state, "DryRunApi_dry_run_call", &args));
    let effects = Result::<CallDryRunEffects<RelayEvent>, Error>::decode_all(&mut &reply[..])
      .unwrap()
      .unwrap();
    effects.execution_result.unwrap();
    assert!(effects.local_xcm.is_none());
    assert_eq!(effects.emitted_events, events);
    let partial = Some(vec![(loc(peer), 1u32), (loc(sender), 1u32)]).encode();
    assert!(
      reads.contains(&partial),
      "reverse open must reach version wrapping"
    );
    let mut demand = vec![];
    let mut forwarded = vec![];
    if fits {
      forwarded.push((loc(peer), vec![open(sender, cap, size), accept(sender)]));
      controlled.extend([accept(peer), open(peer, cap, size)]);
      demand.extend([(loc(peer), 2u32), (loc(sender), 2u32)]);
    }
    forwarded.extend([probe_notice, (loc(sender), controlled)]);
    assert_eq!(effects.forwarded_xcms, forwarded);
    assert_eq!(
      reads.last(),
      Some(&Some(demand).encode()),
      "unexpected discovery demand before unrelated open"
    );
    assert_eq!(root(state), before);
    println!("bidirectional HRMP: depth={depth}, channels={}, discovery and both message histories matched",if fits {2} else {0});
  }
}
