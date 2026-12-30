// Native Rococo diagnostic. Only the signed dispatchable can enter settlement.
use super::{
  BOUNDED_DMP_DESTINATION, Config, DownwardMessageQueueHeads, Pallet, SplitUse, split_refusal,
};
use frame_support::{
  ensure,
  traits::{Get, fungible::Mutate, tokens::Preservation},
};
use sp_runtime::{DispatchError, DispatchResult, traits::AccountIdConversion};
use xcm::{VersionedXcm, latest::prelude::*};

// This trial has no authenticated release. Pending and committed uses both block cleanup.
impl<T: Config> frame_support::traits::Contains<polkadot_primitives::Id> for Pallet<T> {
  fn contains(para: &polkadot_primitives::Id) -> bool {
    u32::from(*para) == BOUNDED_DMP_DESTINATION && SplitUse::<T>::exists()
  }
}

pub(super) fn settle<T: Config>(payer: T::AccountId, max_delivery: u128) -> DispatchResult {
  use codec::Encode;
  // Fixed //Alice public account, not an assertion about production grant authority.
  const ALICE: [u8; 32] = [
    212, 53, 147, 199, 21, 253, 211, 28, 97, 20, 26, 189, 4, 169, 159, 214, 130, 44, 133, 88, 133,
    76, 205, 227, 154, 86, 132, 231, 165, 109, 162, 125,
  ];
  ensure!(payer.encode() == ALICE, DispatchError::BadOrigin);
  ensure!(!SplitUse::<T>::exists(), "split spent");
  ensure!(crate::paras::SplitAvailable::<T>::get(), "split inactive");
  // FRAME rolls both the eligibility debit and pending use back on dispatch error.
  crate::paras::SplitAvailable::<T>::put(false);
  SplitUse::<T>::put(None::<polkadot_primitives::Hash>);
  let fee = Asset::from((Location::parent(), 10_000_000_000u128));
  let principal = Asset::from((Location::parent(), 3_000_000_000_000u128));
  let mut program = Xcm::<()>(alloc::vec![
    ReserveAssetDeposited(fee.clone().into()),
    PayFees { asset: fee },
    ReserveAssetDeposited(principal.into()),
    ClearOrigin,
    DepositAsset {
      assets: AllCounted(1).into(),
      beneficiary: Location::new(
        0,
        [AccountId32 {
          network: None,
          id: [9; 32]
        }]
      ),
    },
  ]);
  let dest = Location::new(0, [Parachain(BOUNDED_DMP_DESTINATION)]);
  let (((config, para, bytes), topic), price) =
    T::SplitRouter::validate(&mut Some(dest), &mut Some(program.clone()))
      .map_err(|_| "split routing")?;
  program.0.push(SetTopic(topic));
  let (fee, principal, _) = split_refusal::parent_split(&program).ok_or("split terms")?;
  ensure!(
    u32::from(para) == BOUNDED_DMP_DESTINATION && bytes == VersionedXcm::from(program).encode(),
    "split wire"
  );
  let [
    Asset {
      id,
      fun: Fungible(delivery),
    },
  ] = price.inner().as_slice()
  else {
    return Err("split price".into());
  };
  ensure!(
    id.0 == Location::here() && *delivery > 0 && *delivery <= max_delivery,
    "split cap"
  );
  let sovereign: T::AccountId = para.into_account_truncating();
  let treasury = T::SplitTreasury::get();
  ensure!(
    payer != treasury && payer != sovereign && treasury != sovereign,
    "split alias"
  );
  let reserve = fee.checked_add(principal).ok_or("split overflow")?;
  for (recipient, amount) in [(treasury, *delivery), (sovereign, reserve)] {
    let exact = amount.try_into().map_err(|_| "split conversion")?;
    let moved = T::Fungible::transfer(&payer, &recipient, exact, Preservation::Preserve)?;
    ensure!(moved == exact, "short transfer");
  }
  Pallet::<T>::can_queue_downward_message(&config, &para, &bytes).map_err(|_| "split transport")?;
  Pallet::<T>::append_checked(&config, para, bytes).map_err(|_| "split append")?;
  SplitUse::<T>::put(Some(DownwardMessageQueueHeads::<T>::get(para)));
  Ok(())
}
