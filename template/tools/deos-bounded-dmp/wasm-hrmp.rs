//! Examine item outcomes inside the simulation; a dry-run root comparison alone cannot show rollback.
use codec::{Compact, Decode, DecodeAll, Encode};
use polkadot_primitives::Header;
use sp_core::storage::StateVersion;
use sp_io::TestExternalities;
use sp_runtime::{DispatchError, ExtrinsicInclusionMode};
use xcm::{latest::prelude::*, VersionedLocation, VersionedXcm};
use xcm_runtime_apis::dry_run::{CallDryRunEffects, Error};

// Partial event projection: fail decoding rather than silently skipping an unexpected event.
#[derive(Debug, Decode)]
enum RelayEvent {
  #[codec(index = 24)]
  Utility(Item),
}
#[derive(Debug, Decode)]
enum Item {
  #[codec(index = 2)]
  CompletedWithErrors,
  #[codec(index = 3)]
  Completed,
  #[codec(index = 4)]
  Failed(DispatchError),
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
  }
}
