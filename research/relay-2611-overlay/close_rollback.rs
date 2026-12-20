//! Uninstrumented close dispatch on the closed 2000 -> 1000 channel.
use super::*;
use codec::DecodeAll;
use frame_support::assert_noop;
use polkadot_runtime_parachains::dmp::{
  inbound_downward_queue::InboundDownwardQueue, QueueDownwardMessageError,
};
use sp_runtime::traits::{BlakeTwo256, Hash as _};
use xcm::{
  latest::prelude::{HrmpChannelClosing, Location, Parachain, SetTopic, Xcm},
  VersionedLocation, VersionedXcm,
};

type Queue = InboundDownwardQueue<Runtime>;
const DEPTH: usize = 33;

#[derive(Debug, PartialEq)]
struct History {
  pages: Vec<(u32, Vec<u8>)>,
  head: Hash,
}

impl History {
  fn read(dest: ParaId) -> Self {
    let pages: Vec<_> = Dmp::dmq_contents_do_not_call_in_consensus(dest)
      .into_iter()
      .map(|message| (message.sent_at, message.msg))
      .collect();
    assert_eq!(Queue::len(dest), Some(pages.len() as u64));
    Self {
      pages,
      head: read_dmq_head(dest),
    }
  }

  fn append(&mut self, body: Vec<u8>) {
    let at = System::block_number();
    self.head = BlakeTwo256::hash_of(&(self.head, at, BlakeTwo256::hash_of(&body)));
    self.pages.push((at, body));
  }
}

fn assert_discovery(peer_count: u32, sender_count: u32) {
  let key = frame_support::storage::storage_prefix(b"XcmPallet", b"VersionDiscoveryQueue");
  let raw = sp_io::storage::get(&key).expect("opening wrapped both unknown destinations");
  let dest = |id| VersionedLocation::from(Location::new(0, [Parachain(id)]));
  assert_eq!(
    Vec::<(VersionedLocation, u32)>::decode_all(&mut &raw[..]).unwrap(),
    [(dest(1000), peer_count), (dest(2000), sender_count)]
  );
}

fn close_with_full_sender(initiator: u32) {
  build_ext().execute_with(|| {
    let id = HrmpChannelId {
      sender: 2000.into(),
      recipient: 1000.into(),
    };
    let by = ParaId::from(initiator);
    let close = || {
      Hrmp::hrmp_close_channel(
        polkadot_runtime_parachains::Origin::Parachain(by).into(),
        id.clone(),
      )
    };
    let notice = VersionedXcm::from(Xcm::<()>(vec![HrmpChannelClosing {
      initiator,
      sender: id.sender.into(),
      recipient: id.recipient.into(),
    }]))
    .encode();
    let cfg = configuration::ActiveConfig::<Runtime>::get();
    let mut sender = History::read(id.sender);
    let mut peer = History::read(id.recipient);
    assert_eq!((sender.pages.len(), peer.pages.len()), (1, 1));
    for i in 1..DEPTH {
      let body = VersionedXcm::from(Xcm::<()>(vec![SetTopic([i as u8; 32])])).encode();
      assert_ok!(Dmp::queue_downward_message(&cfg, id.sender, body.clone()));
      sender.append(body);
    }
    assert_eq!(History::read(id.sender), sender);
    // Sender initiation addresses the peer first, then the bounded sender itself.
    assert_ok!(Dmp::can_queue_downward_message(
      &cfg,
      &id.recipient,
      &notice
    ));
    assert!(matches!(
      Dmp::can_queue_downward_message(&cfg, &id.sender, &notice),
      Err(QueueDownwardMessageError::ExceedsMaxMessageSize)
    ));
    let mut channel = hrmp::HrmpChannels::<Runtime>::get(&id).unwrap();
    assert_eq!(channel.pending_close_dmq_head, None);
    assert_discovery(1, 1);
    assert_noop!(close(), hrmp::Error::<Runtime>::NotificationNotQueued);
    assert_eq!(History::read(id.sender), sender);
    assert_eq!(History::read(id.recipient), peer);
    assert_discovery(1, 1);
    assert!(hrmp::HrmpCloseChannelRequestsList::<Runtime>::get().is_empty());
    assert!(!hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(
      &id
    ));
    assert!(!hrmp::HrmpCloseDrainState::<Runtime>::contains_key(&id));
    assert_eq!(
      hrmp::HrmpChannels::<Runtime>::get(&id).unwrap().encode(),
      channel.encode()
    );

    // Drop one page directly, not via candidate inclusion. MQC history is cumulative.
    assert_eq!(Queue::drop_front_n(id.sender, 1), Some(1));
    sender.pages.remove(0);
    assert_eq!(History::read(id.sender), sender);
    System::set_block_number(System::block_number() + 1);
    assert_ok!(Dmp::can_queue_downward_message(&cfg, &id.sender, &notice));
    assert_ok!(close());
    if by == id.sender {
      peer.append(notice.clone());
    }
    sender.append(notice);
    assert_eq!(History::read(id.recipient), peer);
    assert_eq!(History::read(id.sender), sender);
    assert_discovery(if by == id.sender { 2 } else { 1 }, 2);
    assert_eq!(
      hrmp::HrmpCloseChannelRequestsList::<Runtime>::get(),
      std::slice::from_ref(&id)
    );
    assert!(hrmp::HrmpCloseChannelRequests::<Runtime>::contains_key(&id));
    assert_eq!(
      hrmp::HrmpCloseDrainState::<Runtime>::get(&id),
      Some((sender.head, false))
    );
    channel.pending_close_dmq_head = Some(sender.head);
    assert_eq!(
      hrmp::HrmpChannels::<Runtime>::get(&id).unwrap().encode(),
      channel.encode()
    );
    System::assert_last_event(
      hrmp::Event::<Runtime>::ChannelClosed {
        by_parachain: by,
        channel_id: id.clone(),
      }
      .into(),
    );
    assert_noop!(
      close(),
      hrmp::Error::<Runtime>::CloseHrmpChannelAlreadyUnderway
    );
  });
}

#[test]
fn sender_second_notice_rolls_back_then_retries_once() {
  close_with_full_sender(2000);
}

#[test]
fn recipient_single_notice_rolls_back_then_retries_once() {
  close_with_full_sender(1000);
}
