//! Native verification of the benchmark-only overlay against the pinned relay Runtime.
use polkadot_runtime_parachains::configuration;
use rococo_runtime::{Hrmp, Runtime, RuntimeOrigin, XcmPallet};
use xcm::latest::{Junction::Parachain, Location, VERSION};

// Compare the native main-trie preimages without editing a key or entering a recorded span.
fn without_discovery() -> Vec<(Vec<u8>, Vec<u8>)> {
  let omit = frame_support::storage::storage_prefix(b"XcmPallet", b"VersionDiscoveryQueue");
  let mut entries = Vec::new();
  let mut cursor = Vec::new();
  while let Some(key) = sp_io::storage::next_key(&cursor) {
    if key != omit {
      entries.push((key.clone(), sp_io::storage::get(&key).unwrap().to_vec()));
    }
    cursor = key;
  }
  entries
}

fn with_profile(peer: u32, paid: bool, test: impl FnOnce()) {
  sp_io::TestExternalities::default().execute_with(|| {
    let mut cfg = configuration::ActiveConfig::<Runtime>::get();
    // Leave the stock depth threshold (64) strictly above both controlled states.
    cfg.max_downward_message_size = 512 * 1024;
    cfg.hrmp_max_parachain_inbound_channels = 4;
    cfg.hrmp_max_parachain_outbound_channels = 4;
    cfg.hrmp_channel_max_capacity = 8;
    cfg.hrmp_channel_max_message_size = 65536;
    cfg.hrmp_channel_max_total_size = 8192;
    if paid {
      cfg.hrmp_sender_deposit = 700_000_000_000;
      cfg.hrmp_recipient_deposit = 900_000_000_000;
    }
    configuration::ActiveConfig::<Runtime>::put(cfg);
    XcmPallet::force_default_xcm_version(RuntimeOrigin::root(), Some(VERSION)).unwrap();
    XcmPallet::force_xcm_version(
      RuntimeOrigin::root(),
      Box::new(Location::new(0, [Parachain(peer)])),
      VERSION,
    )
    .unwrap();
    test();
  });
}

fn verify(accept: bool, full: bool) {
  with_profile(1033, false, || {
    Hrmp::verify_controlled_notification(accept, full).unwrap()
  });
  for shapes in [1..4, 4..8] {
    let mut matched = None;
    for setup in shapes {
      with_profile(1033, false, || {
        Hrmp::verify_discovery_setup(accept, full, setup, || {
          let current = without_discovery();
          if let Some(expected) = &matched {
            assert_eq!(
              expected, &current,
              "unmatched setup {setup} outside discovery"
            );
          } else {
            matched = Some(current);
          }
        });
      });
    }
  }
}

#[test]
fn non_system_reservation_and_rollback() {
  for paid in [false, true] {
    for accept in [false, true] {
      for full in [false, true] {
        with_profile(2002, paid, || {
          Hrmp::verify_deposit_setup(accept, full, paid, 0, || ())
        });
        for shapes in [4..8, 8..12] {
          let mut matched = None;
          for setup in shapes {
            with_profile(2002, paid, || {
              Hrmp::verify_deposit_setup(accept, full, paid, setup, || {
                let current = without_discovery();
                if let Some(expected) = &matched {
                  assert_eq!(
                    expected, &current,
                    "unmatched deposit setup {setup} outside discovery"
                  );
                } else {
                  matched = Some(current);
                }
              });
            });
          }
        }
      }
    }
  }
}

#[test]
fn open_last_slot() {
  verify(false, false);
}

#[test]
fn open_full() {
  verify(false, true);
}

#[test]
fn accept_last_slot() {
  verify(true, false);
}

#[test]
fn accept_full() {
  verify(true, true);
}
