//! Fixed offline HRMP manager cases against an unoccupied channel on the scheduled fixture.
use codec::{DecodeAll, Encode};
use polkadot_primitives::{well_known_keys, Hash, Header, HrmpChannelId, InboundDownwardMessage};
use sp_core::{sr25519, Pair};
use sp_io::{
  hashing::{twox_128, twox_64},
  TestExternalities,
};
use sp_runtime::{
  traits::{AccountIdConversion, BlakeTwo256, Hash as _},
  DispatchError, ModuleError, OpaqueExtrinsic,
};
use xcm::{latest::prelude::*, VersionedXcm};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Case {
  Replacement,
  Compound,
  DirectOpen,
  DirectAccept,
  DepositOpen(bool),
  DepositAccept(bool),
}

impl Case {
  pub(super) fn direct(self) -> bool {
    self.open() || matches!(self, Self::DirectAccept | Self::DepositAccept(_))
  }
  fn open(self) -> bool {
    matches!(self, Self::DirectOpen | Self::DepositOpen(_))
  }
  pub(super) fn deposit(self) -> bool {
    matches!(self, Self::DepositOpen(_) | Self::DepositAccept(_))
  }
  fn deposits(self) -> (u128, u128) {
    if matches!(self, Self::DepositOpen(true) | Self::DepositAccept(true)) {
      (SENDER_DEPOSIT, RECIPIENT_DEPOSIT)
    } else {
      (0, 0)
    }
  }
  fn peer(self) -> u32 {
    if self.deposit() {
      2002
    } else {
      PEER
    }
  }
  fn channel(self) -> HrmpChannelId {
    let (sender, recipient) = if self.open() {
      (self.peer(), SENDER)
    } else {
      (SENDER, self.peer())
    };
    HrmpChannelId {
      sender: sender.into(),
      recipient: recipient.into(),
    }
  }
}

const SENDER: u32 = 2000;
const PEER: u32 = 1033;
const SENDER_DEPOSIT: u128 = 700_000_000_000;
const RECIPIENT_DEPOSIT: u128 = 900_000_000_000;

// Pinned FRAME System::Account and Rococo Balances SCALE layout.
#[derive(Clone, Debug, PartialEq, codec::Decode, Encode)]
pub(super) struct Account {
  nonce: u32,
  consumers: u32,
  providers: u32,
  sufficients: u32,
  free: u128,
  reserved: u128,
  frozen: u128,
  flags: u128,
}
fn account(state: &mut TestExternalities, para: u32) -> Account {
  let id: sp_runtime::AccountId32 = polkadot_primitives::Id::from(para).into_account_truncating();
  let key = [
    &twox_128(b"System")[..],
    &twox_128(b"Account"),
    &sp_io::hashing::blake2_128(id.as_ref()),
    id.as_ref(),
  ]
  .concat();
  let raw = state.execute_with(|| sp_io::storage::get(&key).expect("endowed sovereign"));
  Account::decode_all(&mut &raw[..]).unwrap()
}
pub(super) fn deposit_genesis(case: Case, state: &mut TestExternalities) -> [Account; 2] {
  let rows = [account(state, SENDER), account(state, case.peer())];
  for row in &rows {
    assert_eq!(
      (row.free, row.reserved, row.consumers, row.frozen),
      (10_000_000_000_000, 0, 0, 0)
    );
  }
  rows
}
pub(super) fn check_deposits(
  case: Case,
  state: &mut TestExternalities,
  height: u32,
  baseline: &[Account; 2],
) {
  let mut expected = baseline.clone();
  let (sender, recipient) = case.deposits();
  for (row, amount) in expected.iter_mut().zip([
    if !case.open() && height >= 4 {
      sender
    } else {
      0
    },
    if case.open() && (7..=8).contains(&height) {
      sender
    } else if !case.open() && height >= 7 {
      recipient
    } else {
      0
    },
  ]) {
    row.free -= amount;
    row.reserved += amount;
    row.consumers += u32::from(amount != 0);
  }
  assert_eq!(
    [account(state, SENDER), account(state, case.peer())],
    expected,
    "sovereign account rows after block {height}"
  );
}

// Inspect the inner call declaration without the signed sudo/dispatch_as wrapper.
// A bare extrinsic is an input to the information API only: it is never submitted.
pub(super) fn check_direct_declaration(case: Case, call: impl FnOnce(&str, &[u8]) -> Vec<u8>) {
  let channel = case.channel();
  let (blob, expected) = match case {
    Case::DirectOpen | Case::DepositOpen(_) => (
      (5u8, [60u8, 0], channel.recipient, 8u32, 1024u32).encode(),
      Weight::from_parts(804_902_000, 3_975),
    ),
    Case::DirectAccept | Case::DepositAccept(_) => (
      (5u8, [60u8, 1], channel.sender).encode(),
      Weight::from_parts(629_023_000, 4_187),
    ),
    _ => unreachable!("only direct HRMP calls"),
  };
  let xt = OpaqueExtrinsic::from_blob(blob);
  let args = (&xt, u32::try_from(xt.encoded_size()).unwrap()).encode();
  let reply = call("TransactionPaymentApi_query_info", &args);
  // RuntimeDispatchInfo: Weight, DispatchClass (Normal = 0), partial fee (Balance).
  let info = <(Weight, u8, u128)>::decode_all(&mut &reply[..]).unwrap();
  assert_eq!(info, (expected, 0, 0));
  println!(
    "{case:?}: declared {} ps / {} B (bare call info)",
    expected.ref_time(),
    expected.proof_size()
  );
}

pub(super) fn has_call(height: u32) -> bool {
  matches!(height, 4 | 5 | 7..=9)
}

pub(super) fn transaction(
  case: Case,
  genesis: Hash,
  parent: &Header,
  version: &[u8],
) -> Option<OpaqueExtrinsic> {
  // Use only the synthetic preset manager. Setup dispatches the same bounded para-origin
  // request as the empty-state control. The retry changes the outer nonce/era, not the call.
  let height = parent.number + 1;
  if !has_call(height) {
    return None;
  }
  let alice = sr25519::Pair::from_string("//Alice", None).unwrap();
  let sudo = [255u8, 0];
  use super::super::scheduling::signed_fixture;
  // Same compound call at full capacity (4 and 5), after release (7), and after
  // channel installation (9). Block 8 processes the confirmed request in either case.
  let nonce = match height {
    4 => 0,
    5 => 1,
    7 => 2,
    8 => 3,
    9 => 4,
    _ => unreachable!(),
  };
  if case.direct() {
    let channel = case.channel();
    let via_para = [24u8, 7, 50, 0];
    return Some(if height == 9 {
      signed_fixture(
        genesis,
        parent,
        version,
        &alice,
        nonce,
        (sudo, via_para, channel.sender, [60u8, 6], &channel, 1u32),
      )
    } else if case.open() || height == 4 {
      signed_fixture(
        genesis,
        parent,
        version,
        &alice,
        nonce,
        (
          sudo,
          via_para,
          channel.sender,
          [60u8, 0],
          channel.recipient,
          8u32,
          1024u32,
        ),
      )
    } else {
      signed_fixture(
        genesis,
        parent,
        version,
        &alice,
        nonce,
        (sudo, via_para, channel.recipient, [60u8, 1], channel.sender),
      )
    });
  }
  if case == Case::Compound && height != 8 {
    return Some(signed_fixture(
      genesis,
      parent,
      version,
      &alice,
      nonce,
      (sudo, [250u8, 5], SENDER, PEER, 8u32, 1024u32),
    ));
  }
  Some(match height {
    4 => signed_fixture(
      genesis,
      parent,
      version,
      &alice,
      0,
      (sudo, [24u8, 7, 50, 0], SENDER, [60u8, 0], PEER, 2u32, 64u32),
    ),
    8 => signed_fixture(genesis, parent, version, &alice, 3, (sudo, [60u8, 4], 1u32)),
    5 | 7 | 9 => signed_fixture(
      genesis,
      parent,
      version,
      &alice,
      nonce,
      (sudo, [60u8, 7], SENDER, PEER, 8u32, 1024u32),
    ),
    _ => unreachable!(),
  })
}

pub(super) fn check_manager_result(
  case: Case,
  height: u32,
  execute: impl FnOnce() -> Header,
) -> Header {
  let key = [twox_128(b"System"), twox_128(b"Events")].concat();
  let (header, events) = super::super::storage_trace::appends(&key, execute);
  // Each host Append is a single framed EventRecord, not a byte search through its payload.
  // ApplyExtrinsic(2) follows the timestamp and para inherents. Check author and replay.
  let prefix = (0u8, 2u32, [255u8, 0]).encode();
  let expected = match height {
    4 if case == Case::Compound || case.open() => Some(crate::sdk::NOTIFICATION_NOT_QUEUED),
    5 => Some(crate::sdk::NOTIFICATION_NOT_QUEUED),
    8 if case.open() => Some(7),
    8 if case.direct() => Some(10),
    9 if case.open() => None,
    9 if case.direct() => Some(17),
    9 => Some(6),
    _ => None,
  }
  .map_or(Ok(()), |code| {
    Err(DispatchError::Module(ModuleError {
      index: 60,
      error: [code, 0, 0, 0],
      message: None,
    }))
  });
  let results = events
    .iter()
    .filter_map(|e| e.strip_prefix(prefix.as_slice()))
    .map(|data| <(Result<(), DispatchError>, Vec<Hash>)>::decode_all(&mut &data[..]).unwrap())
    .collect::<Vec<_>>();
  assert_eq!(results, [(expected, vec![]), (expected, vec![])]);
  header
}

fn link(head: Hash, at: u32, body: &[u8]) -> Hash {
  BlakeTwo256::hash_of(&(head, at, BlakeTwo256::hash_of(&body)))
}

pub(super) fn check(
  case: Case,
  state: &mut TestExternalities,
  height: u32,
  tail: &[InboundDownwardMessage],
  base: &[u8],
  mqc: &[u8],
  call: impl Fn(&mut TestExternalities, &str, &[u8]) -> Vec<u8>,
) {
  let channel = case.channel();
  let encoded = channel.encode();
  let key = [
    &twox_128(b"Hrmp")[..],
    &twox_128(b"HrmpOpenChannelRequests"),
    &twox_64(&encoded),
    &encoded,
  ]
  .concat();
  let row = state.execute_with(|| sp_io::storage::get(&key).map(|v| v.to_vec()));
  let terms = match (case, height) {
    (Case::Replacement, 4..=6) => Some((false, 64u32, 2u32)),
    (Case::DirectAccept | Case::DepositAccept(_), 4..=6)
    | (Case::DirectOpen | Case::DepositOpen(_), 7..=8) => Some((false, 1024, 8)),
    (Case::DirectAccept | Case::DepositAccept(_), 7..=9)
    | (Case::Compound | Case::Replacement, 7) => Some((true, 1024, 8)),
    _ => None,
  };
  let (paid, _) = case.deposits();
  let request =
    terms.map(|(confirmed, size, cap)| (confirmed, 0u32, paid, size, cap, 8192u32).encode());
  assert_eq!(row, request, "request after block {height}");
  let list_key = [twox_128(b"Hrmp"), twox_128(b"HrmpOpenChannelRequestsList")].concat();
  let requests = state
    .execute_with(|| {
      sp_io::storage::get(&list_key).map(|v| Vec::<HrmpChannelId>::decode_all(&mut &v[..]).unwrap())
    })
    .unwrap_or_default();
  assert_eq!(
    requests,
    request
      .as_ref()
      .map(|_| channel.clone())
      .into_iter()
      .collect::<Vec<_>>()
  );
  for (field, id, count) in [
    (
      "HrmpOpenChannelRequestCount",
      channel.sender,
      u32::from(request.is_some()),
    ),
    (
      "HrmpAcceptedChannelRequestCount",
      channel.recipient,
      u32::from(terms.is_some_and(|(confirmed, _, _)| confirmed)),
    ),
  ] {
    let k = [
      &twox_128(b"Hrmp")[..],
      &twox_128(field.as_bytes()),
      &twox_64(&id.encode()),
      &id.encode(),
    ]
    .concat();
    let actual = state
      .execute_with(|| sp_io::storage::get(&k).map(|v| u32::decode_all(&mut &v[..]).unwrap()))
      .unwrap_or_default();
    assert_eq!(actual, count, "{field} after block {height}");
  }
  let installed = state.execute_with(|| {
    sp_io::storage::get(&well_known_keys::hrmp_channels(channel)).map(|v| v.to_vec())
  });
  assert_eq!(
    installed,
    (!case.direct() && height >= 8).then(|| (
      8u32,
      8192u32,
      1024u32,
      0u32,
      0u32,
      None::<Hash>,
      0u128,
      0u128
    )
      .encode())
  );
  let mut controlled = Hash::from_slice(base);
  let subscribed = case.direct() && height >= 8;
  assert_eq!(
    tail.len(),
    usize::from(height >= 7) + usize::from(subscribed)
  );
  if height >= 7 {
    let instruction = if case.open() {
      HrmpNewChannelOpenRequest {
        sender: case.peer(),
        max_capacity: 8,
        max_message_size: 1024,
      }
    } else {
      HrmpChannelAccepted {
        recipient: case.peer(),
      }
    };
    let notice = VersionedXcm::from(Xcm::<()>(vec![instruction])).encode();
    assert_eq!((tail[0].sent_at, &tail[0].msg), (7, &notice));
    controlled = link(controlled, 7, &notice);
  }
  if case.direct() {
    super::super::discovery::direct_state(state, height);
    if subscribed {
      super::super::discovery::subscription(&tail[1], 8, 8);
      controlled = link(controlled, 8, &tail[1].msg);
    }
  }
  assert_eq!(controlled.as_bytes(), mqc);
  let bytes = call(state, "ParachainHost_dmq_contents", &case.peer().encode());
  let peer = Vec::<InboundDownwardMessage>::decode_all(&mut &bytes[..]).unwrap();
  let mut expected = vec![];
  let mut head = Hash::default();
  let notices: &[(u32, u32, u32)] = match case {
    Case::Replacement => &[(4, 2, 64), (7, 8, 1024)],
    Case::Compound => &[(7, 8, 1024)],
    Case::DirectAccept | Case::DepositAccept(_) => &[(4, 8, 1024)],
    Case::DirectOpen | Case::DepositOpen(_) => &[],
  };
  for &(at, capacity, size) in notices {
    if height >= at {
      let body = VersionedXcm::from(Xcm::<()>(vec![HrmpNewChannelOpenRequest {
        sender: SENDER,
        max_capacity: capacity,
        max_message_size: size,
      }]))
      .encode();
      head = link(head, at, &body);
      expected.push(InboundDownwardMessage {
        sent_at: at,
        msg: body,
      });
    }
  }
  assert_eq!(peer, expected);
  let stored = state
    .execute_with(|| {
      sp_io::storage::get(&well_known_keys::dmq_mqc_head(case.peer().into()))
        .map(|v| Hash::from_slice(&v))
    })
    .unwrap_or_default();
  assert_eq!(stored, head);
  if height >= 4 {
    println!(
      "{case:?}: block={height} peer notices={} controlled appends={} channel installed={}",
      peer.len(),
      tail.len(),
      installed.is_some()
    );
  }
}
