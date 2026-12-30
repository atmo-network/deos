// Diagnostic only. The native harness appends the DEOS predicates below.
use polkadot_primitives::AccountId;
use xcm::{VersionedXcm, latest::prelude::*};

type Balance = u128;

pub(super) fn matches(mut bytes: &[u8]) -> bool {
  VersionedXcm::<()>::decode_all_with_mem_and_depth_limit(&mut bytes)
    .ok()
    .and_then(|wire| Xcm::<()>::try_from(wire).ok())
    .is_some_and(|program| parent_split(&program).is_some())
}
