//! Test-only sibling admission. Existing pages and SDK control traffic stay with XCMP.
use super::{CloseBinding, ParaId, SingleHead, peers};
use crate::XcmpQueue;
use polkadot_sdk::{frame_support::parameter_types, staging_xcm::latest::prelude::*};

parameter_types! {
  pub(crate) static GuardSends: bool = false;
  pub(crate) static RefuseDelivery: bool = false;
  pub(crate) static DeliveryProbeAccount: Option<crate::AccountId> = None;
  pub(crate) static DeliveryProbeBalance: Option<crate::Balance> = None;
}

fn ensure_open(recipient: ParaId) -> Result<(), SendError> {
  if SingleHead::get()
    && GuardSends::get()
    && peers()
      .iter()
      .any(|row| row.recipient == recipient && row.pending.is_some())
  {
    return Err(SendError::Unroutable);
  }
  Ok(())
}

impl SendXcm for CloseBinding {
  type Ticket = <XcmpQueue as SendXcm>::Ticket;

  fn validate(dest: &mut Option<Location>, msg: &mut Option<Xcm<()>>) -> SendResult<Self::Ticket> {
    if let Some((1, [Parachain(id)])) = dest.as_ref().map(Location::unpack) {
      ensure_open((*id).into())?;
    }
    XcmpQueue::validate(dest, msg)
  }

  fn deliver(ticket: Self::Ticket) -> Result<XcmHash, SendError> {
    ensure_open(ticket.0)?;
    if SingleHead::get() {
      if let Some(account) = DeliveryProbeAccount::get() {
        DeliveryProbeBalance::set(Some(crate::Balances::free_balance(&account)));
      }
      if RefuseDelivery::get() {
        return Err(SendError::Unroutable);
      }
    }
    XcmpQueue::deliver(ticket)
  }
}
