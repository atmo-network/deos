//! Native-only observation of the closed relay's session release counts.
use super::*;
use hrmp::release_trace::{take, Entry};
use polkadot_runtime_parachains::paras::Pallet as Paras;
use std::collections::{BTreeMap, BTreeSet};

fn channel() -> HrmpChannelId {
  // Genesis initializes session zero. Start the observation window after setup.
  drop(take());
  let id = HrmpChannelId {
    sender: 2000.into(),
    recipient: 1000.into(),
  };
  let channel = hrmp::HrmpChannels::<Runtime>::get(&id).unwrap();
  assert_eq!((channel.sender_deposit, channel.recipient_deposit), (0, 0));
  id
}

fn request_close(id: &HrmpChannelId) -> Hash {
  assert_ok!(Hrmp::hrmp_close_channel(
    polkadot_runtime_parachains::Origin::Parachain(id.recipient).into(),
    id.clone(),
  ));
  let head = read_dmq_head(id.sender);
  assert_pending(id, head, false);
  assert!(take().is_empty());
  head
}

fn assert_pending(id: &HrmpChannelId, head: Hash, acked: bool) {
  assert_eq!(
    hrmp::HrmpCloseChannelRequestsList::<Runtime>::get(),
    std::slice::from_ref(id)
  );
  assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(id));
  assert_eq!(
    hrmp::HrmpCloseDrainState::<Runtime>::get(id),
    Some((head, acked))
  );
  assert_eq!(
    hrmp::HrmpChannels::<Runtime>::get(id)
      .unwrap()
      .pending_close_dmq_head,
    Some(head)
  );
  assert_eq!(
    hrmp::HrmpEgressChannelsIndex::<Runtime>::get(id.sender),
    [id.recipient]
  );
  assert_eq!(
    hrmp::HrmpIngressChannelsIndex::<Runtime>::get(id.recipient),
    [id.sender]
  );
}

fn assert_removed(id: &HrmpChannelId) {
  assert!(hrmp::HrmpCloseChannelRequestsList::<Runtime>::get().is_empty());
  assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(id));
  assert!(!hrmp::HrmpCloseDrainState::<Runtime>::contains_key(id));
  assert!(!hrmp::HrmpChannels::<Runtime>::contains_key(id));
  assert!(!hrmp::HrmpChannelContents::<Runtime>::contains_key(id));
  assert!(hrmp::HrmpEgressChannelsIndex::<Runtime>::get(id.sender).is_empty());
  assert!(hrmp::HrmpIngressChannelsIndex::<Runtime>::get(id.recipient).is_empty());
}

fn rotate(expected: &[Entry]) {
  advance_session();
  assert_eq!(take(), expected);
}

const IDLE: Entry = Entry::Session {
  outgoing: 0,
  open: 0,
  close: 0,
};

#[test]
fn deferred_until_ack_and_drain_then_released_once() {
  build_ext().execute_with(|| {
    let id = channel();
    // Model the relay queue directly, as in the uninstrumented control.
    hrmp::HrmpChannels::<Runtime>::mutate(&id, |c| {
      let channel = c.as_mut().unwrap();
      channel.msg_count = 1;
      channel.total_size = 64;
    });
    let message = InboundHrmpMessage {
      sent_at: 1u32,
      data: vec![0xaa; 64],
    };
    hrmp::HrmpChannelContents::<Runtime>::insert(&id, vec![message.clone()]);
    let head = request_close(&id);
    rotate(&[IDLE]);
    assert_pending(&id, head, false);
    assert!(Hrmp::try_handle_close_drain_ack(
      id.sender,
      &encode_ack(id.recipient, head.0)
    ));
    rotate(&[IDLE]);
    assert_pending(&id, head, true);
    assert_eq!(hrmp::HrmpChannelContents::<Runtime>::get(&id), [message]);
    hrmp::HrmpChannels::<Runtime>::mutate(&id, |c| {
      let channel = c.as_mut().unwrap();
      channel.msg_count = 0;
      channel.total_size = 0;
    });
    hrmp::HrmpChannelContents::<Runtime>::remove(&id);
    rotate(&[
      Entry::Request(id.clone()),
      Entry::Session {
        outgoing: 0,
        open: 0,
        close: 1,
      },
    ]);
    assert_removed(&id);
    rotate(&[IDLE]);
    assert_removed(&id);
  });
}

fn offboard(outgoing: &[u32]) {
  build_ext().execute_with(|| {
    let id = channel();
    let head = request_close(&id);
    for &para in outgoing {
      assert_ok!(polkadot_runtime_parachains::schedule_para_cleanup::<Runtime>(para.into()));
    }
    rotate(&[IDLE]);
    assert_pending(&id, head, false);
    for &para in outgoing {
      assert!(Paras::<Runtime>::is_offboarding(para.into()));
    }
    // Outgoing cleanup precedes the close loop, including when both peers leave.
    rotate(&[
      Entry::Request(id.clone()),
      Entry::Session {
        outgoing: 1,
        open: 0,
        close: 0,
      },
    ]);
    for para in [id.sender, id.recipient] {
      assert_eq!(
        Paras::<Runtime>::lifecycle(para).is_none(),
        outgoing.contains(&u32::from(para))
      );
    }
    assert_removed(&id);
    rotate(&[IDLE]);
    assert_removed(&id);
  });
}

#[test]
fn sender_offboards() {
  offboard(&[2000]);
}

#[test]
fn recipient_offboards() {
  offboard(&[1000]);
}

#[test]
fn both_offboard() {
  offboard(&[1000, 2000]);
}

fn snapshot() -> BTreeMap<Vec<u8>, Vec<u8>> {
  let mut entries = BTreeMap::new();
  let mut cursor = Vec::new();
  while let Some(key) = sp_io::storage::next_key(&cursor) {
    let value = sp_io::storage::get(&key).unwrap_or_default().to_vec();
    cursor = key.clone();
    entries.insert(key, value);
  }
  entries
}

fn owner(key: &[u8]) -> String {
  const PALLETS: &[&str] = &[
    "System",
    "Babe",
    "Session",
    "Historical",
    "Initializer",
    "Configuration",
    "ParasShared",
    "ParaInclusion",
    "Paras",
    "ParaScheduler",
    "Dmp",
    "Hrmp",
    "ParaSessionInfo",
    "ParasDisputes",
    "ParasSlashing",
    "Coretime",
    "ValidatorManager",
  ];
  for pallet in PALLETS {
    if key.starts_with(&sp_io::hashing::twox_128(pallet.as_bytes())) {
      return (*pallet).into();
    }
  }
  let prefix = &key[..key.len().min(16)];
  format!(
    "unknown:{}",
    prefix
      .iter()
      .map(|byte| format!("{byte:02x}"))
      .collect::<String>()
  )
}

fn changed_owners(
  before: &BTreeMap<Vec<u8>, Vec<u8>>,
  after: &BTreeMap<Vec<u8>, Vec<u8>>,
) -> BTreeSet<String> {
  let mut owners = BTreeSet::new();
  for key in before.keys().chain(after.keys()) {
    if before.get(key) != after.get(key) {
      owners.insert(owner(key));
    }
  }
  owners
}

#[test]
fn session_apply_owners_are_outside_initialize_weight() {
  build_ext().execute_with(|| {
    let id = channel();
    hrmp::HrmpChannels::<Runtime>::mutate(&id, |c| {
      let channel = c.as_mut().unwrap();
      channel.msg_count = 1;
      channel.total_size = 64;
    });
    hrmp::HrmpChannelContents::<Runtime>::insert(
      &id,
      vec![InboundHrmpMessage {
        sent_at: 1u32,
        data: vec![0xaa; 64],
      }],
    );
    let head = request_close(&id);
    rotate(&[IDLE]);
    assert!(Hrmp::try_handle_close_drain_ack(
      id.sender,
      &encode_ack(id.recipient, head.0)
    ));
    rotate(&[IDLE]);
    assert_pending(&id, head, true);
    hrmp::HrmpChannels::<Runtime>::mutate(&id, |c| {
      let channel = c.as_mut().unwrap();
      channel.msg_count = 0;
      channel.total_size = 0;
    });
    hrmp::HrmpChannelContents::<Runtime>::remove(&id);

    // Stage a session rotation exactly as the real block hooks do, but stop
    // before the next Initializer::on_finalize applies the buffered change.
    let n = System::block_number() + 1;
    System::set_block_number(n);
    Babe::on_initialize(n);
    Session::rotate_session();
    Babe::on_finalize(n);
    let n2 = n + 1;
    System::set_block_number(n2);
    let before_apply = snapshot();
    let reported = initializer::Pallet::<Runtime>::on_initialize(n2);
    assert_pending(&id, head, true);
    assert!(hrmp::HrmpChannels::<Runtime>::contains_key(&id));
    initializer::Pallet::<Runtime>::on_finalize(n2);
    let after_apply = snapshot();
    assert_removed(&id);
    assert_eq!(
      take(),
      &[
        Entry::Request(id.clone()),
        Entry::Session {
          outgoing: 0,
          open: 0,
          close: 1,
        },
      ]
    );

    let owners = changed_owners(&before_apply, &after_apply);
    eprintln!("unweighted session apply owners: {owners:?}");
    let expected: BTreeSet<String> = [
      "Initializer",
      "ParasShared",
      "ParaScheduler",
      "ParaSessionInfo",
      "Hrmp",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(owners, expected);

    let n3 = n2 + 1;
    System::set_block_number(n3);
    let idle = initializer::Pallet::<Runtime>::on_initialize(n3);
    assert_eq!(reported, idle);
  });
}
