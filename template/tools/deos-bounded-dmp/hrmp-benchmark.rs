//! Diagnostic benchmark setup and verification for the fresh controlled Rococo profile only.
use super::*;
use frame_support::{
  storage::{storage_prefix, unhashed},
  traits::UnfilteredDispatchable,
  Blake2_128Concat, StorageHasher, Twox64Concat,
};
use xcm::{
  latest::{
    Instruction::{HrmpChannelAccepted, HrmpNewChannelOpenRequest, SetTopic},
    Junction::Parachain,
    Location, Xcm,
  },
  VersionedLocation, VersionedXcm,
};

const DEST: u32 = 2000;
const PEER: u32 = 1033;
const PUBLIC_PEER: u32 = 2002;
const ENDOWMENT: Balance = 10_000_000_000_000;
pub(super) const DEPOSITS: [Balance; 2] = [700_000_000_000, 900_000_000_000];

const OTHER: u32 = 2001;
const AUX_START: u32 = 3000;
const WIDE_AUX_START: u32 = u32::MAX - 101;
const DISCOVERY_LIMIT: usize = 100;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DemandSetup {
  Original,
  MatchedEmpty,
  Update,
  Append,
  Limit { wide: bool, fill: DiscoveryFill },
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DiscoveryFill {
  Empty,
  Update,
  Append,
  Miss,
}

impl DemandSetup {
  pub(super) fn from_index(index: u32) -> Self {
    match index {
      0 => Self::Original,
      1 => Self::MatchedEmpty,
      2 => Self::Update,
      3 => Self::Append,
      4..=11 => Self::Limit {
        wide: index >= 8,
        fill: match index % 4 {
          0 => DiscoveryFill::Empty,
          1 => DiscoveryFill::Update,
          2 => DiscoveryFill::Append,
          _ => DiscoveryFill::Miss,
        },
      },
      _ => unreachable!("invalid benchmark category"),
    }
  }

  fn auxiliary(self) -> core::ops::Range<u32> {
    match self {
      Self::Original => 0..0,
      Self::MatchedEmpty | Self::Update | Self::Append => OTHER..OTHER + 1,
      Self::Limit { wide, .. } => {
        let start = if wide { WIDE_AUX_START } else { AUX_START };
        start..start + DISCOVERY_LIMIT as u32
      }
    }
  }

  fn prior(self) -> Vec<u32> {
    let first = self.auxiliary().take(DISCOVERY_LIMIT - 1);
    match self {
      Self::Original | Self::MatchedEmpty => vec![],
      Self::Update => vec![DEST],
      Self::Append => vec![OTHER],
      Self::Limit { fill, .. } => match fill {
        DiscoveryFill::Empty => vec![],
        DiscoveryFill::Update => first.chain([DEST]).collect(),
        DiscoveryFill::Append => first.collect(),
        DiscoveryFill::Miss => self.auxiliary().collect(),
      },
    }
  }

  fn check(self, committed: bool) {
    let entry = |id, count: u32| {
      (
        VersionedLocation::from(Location::new(0, [Parachain(id)])),
        count,
      )
    };
    let prior = self.prior();
    let mut expected: Vec<_> = prior
      .iter()
      .map(|&id| entry(id, if committed && id == DEST { 2 } else { 1 }))
      .collect();
    if committed && expected.len() < DISCOVERY_LIMIT && !prior.contains(&DEST) {
      expected.push(entry(DEST, 1));
    }
    let raw = unhashed::get_raw(&storage_prefix(b"XcmPallet", b"VersionDiscoveryQueue"));
    assert_eq!(raw, (!expected.is_empty()).then(|| expected.encode()));
    if let Self::Limit { wide: true, fill } = self {
      let size = match (fill, committed) {
        (DiscoveryFill::Empty, false) => None,
        (DiscoveryFill::Empty, true) => Some(11),
        (DiscoveryFill::Append, false) => Some(1_289),
        (DiscoveryFill::Update, _) | (DiscoveryFill::Append, true) => Some(1_299),
        (DiscoveryFill::Miss, _) => Some(1_302),
      };
      assert_eq!(raw.as_ref().map(Vec::len), size);
    }
  }
}

// Change only the host's list, before FRAME commits setup and pre-reads the remaining keys.
pub(super) fn select_whitelist(mask: u32) {
  use frame_benchmarking::benchmarking::{get_whitelist, set_whitelist};
  let mut list = get_whitelist();
  for (bit, field) in [
    (1, &b"VersionDiscoveryQueue"[..]),
    (2, &b"SafeXcmVersion"[..]),
  ] {
    let key = storage_prefix(b"XcmPallet", field);
    let matches = |entry: &frame_support::traits::TrackedStorageKey| {
      entry.child_trie_key.is_none() && entry.key == key
    };
    assert_eq!(list.iter().filter(|entry| matches(entry)).count(), 1);
    if mask & bit != 0 {
      list.retain(|entry| !matches(entry));
    }
  }
  set_whitelist(list.clone());
  assert_eq!(get_whitelist(), list);
}

fn topic(i: u8) -> Vec<u8> {
  VersionedXcm::from(Xcm::<()>(vec![SetTopic([i; 32])])).encode()
}

pub(super) struct Fixture {
  channel: HrmpChannelId,
  accept: bool,
  full: bool,
  encoded_call: Vec<u8>,
  prior_list: Option<Vec<u8>>,
  setup: DemandSetup,
  deposits: Option<DepositCheck>,
}

struct DepositCheck {
  amounts: [Balance; 2],
  rows: [Vec<u8>; 2],
}

impl DepositCheck {
  fn accounts<T: Config>() -> [T::AccountId; 2] {
    [DEST, PUBLIC_PEER].map(|id| ParaId::from(id).into_account_truncating())
  }

  fn row<T: Config>(who: &T::AccountId) -> Vec<u8> {
    frame_system::Account::<T>::get(who).encode()
  }

  fn balances<T: Config>(who: &T::AccountId, reserved: Balance) {
    assert_eq!(
      T::Currency::free_balance(who),
      (ENDOWMENT - reserved).unique_saturated_into()
    );
    assert_eq!(
      T::Currency::reserved_balance(who),
      reserved.unique_saturated_into()
    );
  }

  fn start<T: Config>(accept: bool, amounts: [Balance; 2]) -> Self {
    let accounts = Self::accounts::<T>();
    Self::balances::<T>(&accounts[0], if accept { amounts[0] } else { 0 });
    Self::balances::<T>(&accounts[1], 0);
    Self {
      amounts,
      rows: accounts.each_ref().map(Self::row::<T>),
    }
  }

  fn verify<T: Config>(&self, accept: bool, full: bool) {
    let [sender, recipient] = self.amounts;
    let [dest, actor] = Self::accounts::<T>();
    assert_eq!(Self::row::<T>(&dest), self.rows[0]);
    let amount = if full {
      0
    } else if accept {
      recipient
    } else {
      sender
    };
    Self::balances::<T>(&actor, amount);
    if amount == 0 {
      assert_eq!(Self::row::<T>(&actor), self.rows[1]);
    }
  }

  pub(super) fn check_whitelist<T: Config>() {
    let list = frame_benchmarking::benchmarking::get_whitelist();
    for who in Self::accounts::<T>() {
      let key = frame_system::Account::<T>::hashed_key_for(who);
      assert!(!list
        .iter()
        .any(|entry| entry.child_trie_key.is_none() && entry.key == key));
    }
  }
}

impl Fixture {
  pub(super) fn prepare<T: Config>(accept: bool, full: bool) -> Self
  where
    <T as frame_system::Config>::RuntimeOrigin: From<crate::Origin>,
  {
    Self::prepare_with::<T>(accept, full, DemandSetup::Original)
  }

  pub(super) fn prepare_with<T: Config>(accept: bool, full: bool, setup: DemandSetup) -> Self
  where
    <T as frame_system::Config>::RuntimeOrigin: From<crate::Origin>,
  {
    Self::prepare_inner::<T>(accept, full, setup, None)
  }

  pub(super) fn prepare_deposit<T: Config>(
    accept: bool,
    full: bool,
    paid: bool,
    setup: DemandSetup,
  ) -> Self
  where
    <T as frame_system::Config>::RuntimeOrigin: From<crate::Origin>,
  {
    let amounts = if paid { DEPOSITS } else { [0, 0] };
    Self::prepare_inner::<T>(accept, full, setup, Some(amounts))
  }

  pub(super) fn keep_account_witness<T: Config>() {
    select_whitelist(3);
    DepositCheck::check_whitelist::<T>();
  }

  fn prepare_inner<T: Config>(
    accept: bool,
    full: bool,
    setup: DemandSetup,
    amounts: Option<[Balance; 2]>,
  ) -> Self
  where
    <T as frame_system::Config>::RuntimeOrigin: From<crate::Origin>,
  {
    frame_system::Pallet::<T>::set_block_number(1u32.into());
    let config = configuration::ActiveConfig::<T>::get();
    assert!(config.hrmp_channel_max_capacity >= 8 && config.hrmp_channel_max_message_size >= 1024);
    let peer = if let Some(expected) = amounts {
      assert_eq!(
        [config.hrmp_sender_deposit, config.hrmp_recipient_deposit],
        expected
      );
      assert!(!ParaId::from(DEST).is_system() && !ParaId::from(PUBLIC_PEER).is_system());
      PUBLIC_PEER
    } else {
      PEER
    };
    let auxiliary = setup.auxiliary();
    let funding = if amounts.is_some() {
      ENDOWMENT.unique_saturated_into()
    } else {
      T::Currency::minimum_balance()
    };
    for id in [DEST, peer].into_iter().chain(auxiliary.clone()) {
      register_parachain_with_balance::<T>(id.into(), funding);
      assert_eq!(dmp::Pallet::<T>::dmq_length(id.into()), 0);
    }
    // Check the concrete profile before either outcome; refusal rolls back the evidence
    // of version discovery. No test-only version storage write is needed.
    let version = xcm::latest::VERSION;
    assert_eq!(
      unhashed::get::<u32>(&storage_prefix(b"XcmPallet", b"SafeXcmVersion")),
      Some(version)
    );
    for (para, expected) in [(DEST, None), (peer, Some(version))]
      .into_iter()
      .chain(auxiliary.clone().map(|id| (id, None)))
    {
      let location = VersionedLocation::from(Location::new(0, [Parachain(para)]));
      let key = [
        storage_prefix(b"XcmPallet", b"SupportedVersion").as_slice(),
        &Twox64Concat::hash(&version.encode()),
        &Blake2_128Concat::hash(&location.encode()),
      ]
      .concat();
      assert_eq!(unhashed::get::<u32>(&key), expected);
    }
    let (sender, recipient) = if accept { (DEST, peer) } else { (peer, DEST) };
    let channel = HrmpChannelId {
      sender: sender.into(),
      recipient: recipient.into(),
    };
    let call = if accept {
      assert_ok!(Hrmp::<T>::init_open_channel(
        channel.sender,
        channel.recipient,
        8,
        1024
      ));
      Call::<T>::hrmp_accept_open_channel {
        sender: channel.sender,
      }
    } else {
      Call::<T>::hrmp_init_open_channel {
        recipient: channel.recipient,
        proposed_max_capacity: 8,
        proposed_max_message_size: 1024,
      }
    };
    // Genesis may have processed zero preopens and stored an encoded empty list.
    // Refusal must preserve those bytes (or the absence of the key), not normalize them.
    let prior_list = unhashed::get_raw(&HrmpOpenChannelRequestsList::<T>::hashed_key());
    if accept {
      assert_eq!(prior_list, Some(vec![channel.clone()].encode()));
    } else if let Some(bytes) = &prior_list {
      assert_eq!(bytes, &Vec::<HrmpChannelId>::new().encode());
    }
    DemandSetup::Original.check(false);
    // All matched arms enqueue the same topic at every destination. Only the messages
    // taking the real version-wrap path create demand. Sending to DEST last allows the
    // 100-entry update arm to locate its existing entry at the final position.
    let matched = !auxiliary.is_empty();
    let prior = setup.prior();
    for id in auxiliary.chain(matched.then_some(DEST)) {
      if prior.contains(&id) {
        Hrmp::<T>::send_to_para(
          "discovery fixture",
          &config,
          id.into(),
          Hrmp::<T>::wrap_notification(|| Xcm(vec![SetTopic([0; 32])])),
        )
        .unwrap();
      } else {
        dmp::Pallet::<T>::queue_downward_message(&config, id.into(), topic(0)).unwrap();
      }
    }
    setup.check(false);
    for i in u8::from(matched)..if full { 33 } else { 32 } {
      dmp::Pallet::<T>::queue_downward_message(&config, DEST.into(), topic(i)).unwrap();
    }
    Self {
      channel,
      accept,
      full,
      encoded_call: call.encode(),
      prior_list,
      setup,
      deposits: amounts.map(|a| DepositCheck::start::<T>(accept, a)),
    }
  }

  fn peer(&self) -> u32 {
    if self.accept {
      self.channel.recipient.into()
    } else {
      self.channel.sender.into()
    }
  }

  pub(super) fn dispatch<T: Config>(&self) -> frame_support::dispatch::DispatchResultWithPostInfo
  where
    <T as frame_system::Config>::RuntimeOrigin: From<crate::Origin>,
  {
    Call::<T>::decode(&mut &self.encoded_call[..])
      .unwrap()
      .dispatch_bypass_filter(crate::Origin::Parachain(self.peer().into()).into())
  }

  pub(super) fn verify<T: Config>(
    &self,
    result: frame_support::dispatch::DispatchResultWithPostInfo,
  ) {
    if self.full {
      assert_eq!(
        result.unwrap_err().error,
        Error::<T>::NotificationNotQueued.into()
      );
    } else {
      assert_ok!(result);
    }
    if let Some(check) = &self.deposits {
      check.verify::<T>(self.accept, self.full);
    }
    let sender_deposit = self.deposits.as_ref().map_or(0, |check| check.amounts[0]);
    let exists = self.accept || !self.full;
    let confirmed = self.accept && !self.full;
    let c = &self.channel;
    let row = HrmpOpenChannelRequests::<T>::get(c);
    assert_eq!(row.is_some(), exists);
    if let Some(row) = row {
      assert_eq!(
        (
          row.confirmed,
          row._age,
          row.sender_deposit,
          row.max_capacity,
          row.max_message_size,
          row.max_total_size
        ),
        (
          confirmed,
          0,
          sender_deposit,
          8,
          1024,
          configuration::ActiveConfig::<T>::get().hrmp_channel_max_total_size
        )
      );
    }
    let list = unhashed::get_raw(&HrmpOpenChannelRequestsList::<T>::hashed_key());
    if self.full {
      assert_eq!(list, self.prior_list);
    } else {
      assert_eq!(list, Some(vec![c.clone()].encode()));
    }
    assert_eq!(
      HrmpOpenChannelRequestCount::<T>::try_get(c.sender).ok(),
      exists.then_some(1)
    );
    assert_eq!(
      HrmpAcceptedChannelRequestCount::<T>::try_get(c.recipient).ok(),
      confirmed.then_some(1)
    );
    assert!(!HrmpChannels::<T>::contains_key(c));
    self.setup.check(!self.full);
    let open = |sender| {
      VersionedXcm::from(Xcm::<()>(vec![HrmpNewChannelOpenRequest {
        sender,
        max_capacity: 8,
        max_message_size: 1024,
      }]))
      .encode()
    };
    let mut controlled: Vec<_> = (0..if self.full { 33 } else { 32 }).map(topic).collect();
    if !self.full {
      controlled.push(if self.accept {
        VersionedXcm::from(Xcm::<()>(vec![HrmpChannelAccepted {
          recipient: self.peer(),
        }]))
        .encode()
      } else {
        open(self.peer())
      });
    }
    let peer = if self.accept {
      vec![open(DEST)]
    } else {
      vec![]
    };
    let other = self.setup.auxiliary().map(|id| (id.into(), vec![topic(0)]));
    for (para, bodies) in [(ParaId::from(DEST), controlled), (self.peer().into(), peer)]
      .into_iter()
      .chain(other)
    {
      let at = frame_system::Pallet::<T>::block_number();
      let meta =
        dmp::DownwardMessageQueueMeta::<T>::get(para).map(|m| (m.first_full, m.first_free));
      assert_eq!(
        meta,
        (!bodies.is_empty()).then_some((0, bodies.len() as u64))
      );
      let pages = dmp::Pallet::<T>::dmq_contents_do_not_call_in_consensus(para);
      assert_eq!(pages.len(), bodies.len());
      let mut head = Hash::default();
      for (page, body) in pages.into_iter().zip(bodies) {
        assert_eq!((page.sent_at, &page.msg), (at, &body));
        head = BlakeTwo256::hash_of(&(head, at, T::Hashing::hash_of(&body)));
      }
      assert_eq!(dmp::DownwardMessageQueueHeads::<T>::get(para), head);
    }
  }
}
