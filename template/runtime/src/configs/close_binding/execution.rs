//! Test-only parent queue discriminator. No change to DMP bytes, Relay MQC or XCM IDs.
use super::{CloseBinding, SingleHead, outbound_notice, peers, save};
use crate::{Hash, configs::RuntimeXcmProcessor};
use polkadot_sdk::{
  cumulus_primitives_core::AggregateMessageOrigin,
  frame_support::{
    parameter_types,
    traits::{ProcessMessage, ProcessMessageError},
    weights::{Weight, WeightMeter},
  },
  staging_xcm::latest::{Instruction, Location, Result as XcmResult},
  staging_xcm_builder::AllowHrmpNotificationsFromRelayChain,
  staging_xcm_executor::traits::{HandleHrmpChannelClosing, Properties, ShouldExecute},
};
use std::cell::Cell;

parameter_types! {
  pub(crate) static ExecuteNotices: bool = false;
  pub(crate) static DeferHead: Option<Hash> = None;
}

#[derive(Clone, Copy)]
struct Invocation {
  initiator: u32,
  recipient: u32,
  head: Hash,
  called: bool,
}

thread_local! {
  // The head survives between blocks only in the actual queued item. This
  // synchronous scope passes it through the SDK's argument-only callback.
  static ACTIVE: Cell<Option<Invocation>> = const { Cell::new(None) };
}

struct Restore(Option<Invocation>);
impl Drop for Restore {
  fn drop(&mut self) {
    ACTIVE.set(self.0);
  }
}

impl ProcessMessage for CloseBinding {
  type Origin = AggregateMessageOrigin;

  fn process_message(
    message: &[u8],
    origin: Self::Origin,
    meter: &mut WeightMeter,
    id: &mut [u8; 32],
  ) -> Result<bool, ProcessMessageError> {
    let batch = super::parent_batch::BatchSplits::get();
    let stamped = batch || (SingleHead::get() && ExecuteNotices::get());
    if stamped
      && let Some(result) =
        crate::configs::xcm_config::process_deferred(&origin, message, meter, id)
    {
      return result;
    }
    if batch && origin == AggregateMessageOrigin::Parent {
      // No stock fallback for an unrecognized or unfunded private envelope.
      return Err(ProcessMessageError::Yield);
    }
    if !stamped || origin != AggregateMessageOrigin::Parent {
      if origin == AggregateMessageOrigin::Parent
        && let Some(result) = crate::configs::xcm_config::process_split(message, meter, id)
      {
        return result;
      }
      return RuntimeXcmProcessor::process_message(message, origin, meter, id);
    }
    let (stamp, body) = message
      .split_at_checked(32)
      .ok_or(ProcessMessageError::Corrupt)?;
    let head = Hash::from_slice(stamp);
    if DeferHead::get() == Some(head) {
      return Err(ProcessMessageError::Yield);
    }
    *id = polkadot_sdk::sp_io::hashing::blake2_256(body);
    let invocation = outbound_notice(body).map(|(initiator, recipient)| Invocation {
      initiator,
      recipient,
      head,
      called: false,
    });
    let _restore = Restore(ACTIVE.replace(invocation));
    let result = RuntimeXcmProcessor::process_message(body, origin, meter, id);
    if invocation.is_some() && matches!(result, Ok(true)) {
      assert!(
        ACTIVE.get().is_some_and(|active| active.called),
        "successful notice must invoke the handler"
      );
    }
    result
  }
}

impl ShouldExecute for CloseBinding {
  fn should_execute<Call>(
    origin: &Location,
    instructions: &mut [Instruction<Call>],
    max_weight: Weight,
    properties: &mut Properties,
  ) -> Result<(), ProcessMessageError> {
    if ACTIVE.get().is_none() {
      return Err(ProcessMessageError::Unsupported);
    }
    AllowHrmpNotificationsFromRelayChain::should_execute(
      origin,
      instructions,
      max_weight,
      properties,
    )
  }
}

impl HandleHrmpChannelClosing for CloseBinding {
  fn handle(initiator: u32, sender: u32, recipient: u32) -> XcmResult {
    let Some(mut active) = ACTIVE.get() else {
      return Ok(());
    };
    assert_eq!(
      (initiator, sender, recipient),
      (
        active.initiator,
        u32::from(crate::ParachainInfo::parachain_id()),
        active.recipient
      )
    );
    assert!(!active.called);
    active.called = true;
    ACTIVE.set(Some(active));
    let mut rows = peers();
    if let Some(row) = rows.iter_mut().find(|row| {
      row.ingested && row.recipient == recipient.into() && row.pending == Some(active.head)
    }) {
      row.executed = true;
      save(&rows);
    }
    Ok(())
  }
}
