//! Examine item outcomes inside the simulation; a dry-run root comparison alone cannot show rollback.
use codec::{Compact, Decode, DecodeAll, Encode};
use polkadot_primitives::{Header, HrmpChannelId, Id};
#[path = "request-reads.rs"]
mod request_reads;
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
  #[codec(index = 4)]
  ForceOpened(Id, Id, u32, u32),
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

pub(super) fn compound(
  state: &mut TestExternalities,
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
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
  let root = |s: &mut TestExternalities| s.execute_with(|| sp_io::storage::root(StateVersion::V1));
  let before = root(state);
  let sender = 2000u32;
  let peer = 1000u32;
  let location = |id| VersionedLocation::from(Location::new(0, [Parachain(id)]));
  for depth in [32u8, 33] {
    // Utility::force_batch keeps successful items. Populate the DMQ *after* dry-run queue clearing;
    // then call the same compound wrapper twice without clearing anything between attempts.
    let mut args = ([0u8, 0, 24, 4], Compact(u32::from(depth) + 2)).encode();
    let mut controlled = Vec::new();
    for tag in 0..depth {
      let msg = VersionedXcm::from(Xcm::<()>(vec![SetTopic([tag; 32])]));
      ([250u8, 4], sender, &msg).encode_to(&mut args);
      controlled.push(msg);
    }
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
    let events = effects.emitted_events;
    let n = usize::from(depth);
    assert_eq!(events.len(), n + 3, "{events:?}");
    assert!(events[..n]
      .iter()
      .all(|e| matches!(e, RelayEvent::Utility(Item::Completed))));
    assert!(matches!(
      events[n + 2],
      RelayEvent::Utility(Item::CompletedWithErrors)
    ));
    let failed = |i: usize, code| {
      assert!(
        matches!(&events[i], RelayEvent::Utility(Item::Failed(DispatchError::Module(m))) if m.index == 60 && m.error == [code,0,0,0]),
        "{:?}",
        events[i]
      )
    };
    let mut expected = Vec::new();
    if depth == 32 {
      assert!(matches!(events[n], RelayEvent::Utility(Item::Completed)));
      failed(n + 1, 7); // OpenHrmpChannelAlreadyRequested, not a second pair of notices.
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
      failed(n, 20); // NotificationNotQueued from accept, after open to the roomy peer.
      failed(n + 1, 20); // A leaked open request would instead reject the duplicate open.
    }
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
  let mut controlled = vec![];
  let mut notices = vec![];
  let notice = |capacity, size| {
    VersionedXcm::from(Xcm::<()>(vec![HrmpNewChannelOpenRequest {
      sender: sender.into(),
      max_capacity: capacity,
      max_message_size: size,
    }]))
  };
  notices.push(notice(2, 64));
  for tag in 0..depth {
    let msg = VersionedXcm::from(Xcm::<()>(vec![SetTopic([tag; 32])]));
    ([250u8, 4], sender, &msg).encode_to(&mut args);
    controlled.push(msg);
    events.push(Utility(Item::Completed));
  }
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
  let failed = |code| {
    Utility(Item::Failed(DispatchError::Module(
      sp_runtime::ModuleError {
        index: 60,
        error: [code, 0, 0, 0],
        message: None,
      },
    )))
  };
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
      failed(20),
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
    events.extend([
      Hrmp(ChannelEvent::ForceOpened(sender, peer, 8, 1024)),
      Utility(Item::Completed),
      failed(17),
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
