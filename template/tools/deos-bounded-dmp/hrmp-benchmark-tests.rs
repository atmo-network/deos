//! Native verification of the benchmark-only overlay against the pinned relay Runtime.
use polkadot_runtime_parachains::configuration;
use rococo_runtime::{Hrmp, Runtime, RuntimeOrigin, XcmPallet};
use xcm::latest::{Junction::Parachain, Location, VERSION};

fn verify(accept: bool, full: bool) {
  sp_io::TestExternalities::default().execute_with(|| {
    let mut cfg = configuration::ActiveConfig::<Runtime>::get();
    // Leave the stock depth threshold (64) strictly above both controlled states.
    cfg.max_downward_message_size = 512 * 1024;
    cfg.hrmp_max_parachain_inbound_channels = 4;
    cfg.hrmp_max_parachain_outbound_channels = 4;
    cfg.hrmp_channel_max_capacity = 8;
    cfg.hrmp_channel_max_message_size = 65536;
    cfg.hrmp_channel_max_total_size = 8192;
    configuration::ActiveConfig::<Runtime>::put(cfg);
    XcmPallet::force_default_xcm_version(RuntimeOrigin::root(), Some(VERSION)).unwrap();
    XcmPallet::force_xcm_version(
      RuntimeOrigin::root(),
      Box::new(Location::new(0, [Parachain(1033)])),
      VERSION,
    )
    .unwrap();
    Hrmp::verify_controlled_notification(accept, full).unwrap();
  });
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
