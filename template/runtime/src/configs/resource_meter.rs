//! Transaction-extension binding for the shared block-resource meter.

use super::*;

use codec::{Decode, DecodeWithMemTracking, Encode};
use pallet_deos_actors::{BlockResourceDomain, BlockResourceReservation};
use polkadot_sdk::sp_runtime::{
  DispatchResult, impl_tx_ext_default,
  traits::{DispatchInfoOf, PostDispatchInfoOf, TransactionExtension},
  transaction_validity::{InvalidTransaction, TransactionValidityError},
};
use scale_info::TypeInfo;

const MISSING_RESOURCE_STATE: u8 = 42;
const STALE_RESOURCE_STATE: u8 = 43;
const RESOURCE_RESERVATION_REJECTED: u8 = 44;
const RESOURCE_SETTLEMENT_REJECTED: u8 = 45;

#[derive(Clone, Debug, Decode, DecodeWithMemTracking, Encode, Eq, PartialEq, TypeInfo)]
pub struct BlockResourceMeterExtension;

impl TransactionExtension<RuntimeCall> for BlockResourceMeterExtension {
  const IDENTIFIER: &'static str = "BlockResourceMeter";
  type Implicit = ();
  type Val = ();
  type Pre = (BlockResourceReservation, Weight);

  fn weight(&self, _call: &RuntimeCall) -> Weight {
    #[cfg(all(test, not(feature = "runtime-benchmarks")))]
    let _span = crate::tests::production_block_replay::meter_attribution::span("weight");
    <crate::weights::pallet_deos_actors::SubstrateWeight<Runtime> as pallet_deos_actors::WeightInfo>::block_resource_meter_extension()
  }

  fn prepare(
    self,
    _val: Self::Val,
    _origin: &<RuntimeCall as polkadot_sdk::sp_runtime::traits::Dispatchable>::RuntimeOrigin,
    call: &RuntimeCall,
    info: &DispatchInfoOf<RuntimeCall>,
    len: usize,
  ) -> Result<Self::Pre, TransactionValidityError> {
    #[cfg(all(test, not(feature = "runtime-benchmarks")))]
    let _span = crate::tests::production_block_replay::meter_attribution::span("prepare");
    let mut state = pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get()
      .ok_or(InvalidTransaction::Custom(MISSING_RESOURCE_STATE))?;
    state
      .ensure_block(System::block_number())
      .map_err(|_| InvalidTransaction::Custom(STALE_RESOURCE_STATE))?;
    // Mirror CheckWeight. The authorized code blob is copied, so FRAME charges
    // all encoded bytes to proof size but excludes the blob from decoding time.
    let copied = match call {
      RuntimeCall::System(frame_system::Call::apply_authorized_upgrade { code }) => {
        code.len().min(len)
      }
      _ => 0,
    };
    let charged = frame_system::extrinsic_pre_dispatch_weight::<Runtime>(
      &RuntimeBlockWeights::get(),
      info,
      len - copied,
    )
    .saturating_add_proof_size(copied as u64);
    let reservation = state
      .reserve(
        state
          .budget()
          .map_err(|_| InvalidTransaction::Custom(RESOURCE_RESERVATION_REJECTED))?
          .limits(),
        BlockResourceDomain::UserDispatch,
        charged,
      )
      .map_err(|error| match error {
        pallet_deos_actors::BlockResourceError::LimitExceeded => {
          InvalidTransaction::ExhaustsResources
        }
        _ => InvalidTransaction::Custom(RESOURCE_RESERVATION_REJECTED),
      })?;
    pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(state);
    Ok((reservation, charged))
  }

  fn post_dispatch_details(
    (mut pre, charged): Self::Pre,
    info: &DispatchInfoOf<RuntimeCall>,
    post_info: &PostDispatchInfoOf<RuntimeCall>,
    _len: usize,
    _result: &DispatchResult,
  ) -> Result<Weight, TransactionValidityError> {
    #[cfg(all(test, not(feature = "runtime-benchmarks")))]
    let _span = crate::tests::production_block_replay::meter_attribution::span("post");
    // Reclaim dispatch work once. Base, decoding and encoded bytes stay charged.
    let actual = charged.saturating_sub(post_info.calc_unspent(info));
    let mut state = pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get()
      .ok_or(InvalidTransaction::Custom(MISSING_RESOURCE_STATE))?;
    state
      .ensure_block(System::block_number())
      .and_then(|()| state.settle(&mut pre, actual))
      .map_err(|_| InvalidTransaction::Custom(RESOURCE_SETTLEMENT_REJECTED))?;
    pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(state);
    Ok(Weight::zero())
  }

  impl_tx_ext_default!(RuntimeCall; validate);
}

#[cfg(test)]
mod tests {
  use super::*;
  use polkadot_sdk::frame_support::dispatch::GetDispatchInfo;

  fn remark() -> (RuntimeCall, DispatchInfoOf<RuntimeCall>) {
    let call = RuntimeCall::System(frame_system::Call::remark { remark: Vec::new() });
    let mut info = call.get_dispatch_info();
    info.extension_weight = BlockResourceMeterExtension.weight(&call);
    (call, info)
  }

  fn external_state(block: BlockNumber) -> pallet_deos_actors::BlockResourceState<BlockNumber> {
    let mut state = pallet_deos_actors::BlockResourceState::new(block);
    state
      .begin_prepass(BlockResourceBudgetValue::get())
      .expect("fresh state opens"); // deos-bypass: panic-owner — test constructs a fresh state with no reservations.
    state.open_external_phase().expect("empty prepass closes"); // deos-bypass: panic-owner — preceding transition establishes PrepassExecuting without reservations.
    state
  }

  #[test]
  fn prepare_rejects_missing_stale_and_over_capacity_state_distinctly() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      pallet_deos_actors::CurrentBlockResourceState::<Runtime>::kill();
      let (call, mut info) = remark();
      let origin = RuntimeOrigin::none();
      assert_eq!(
        BlockResourceMeterExtension.prepare((), &origin, &call, &info, 0),
        Err(InvalidTransaction::Custom(MISSING_RESOURCE_STATE).into())
      );

      pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(external_state(0));
      assert_eq!(
        BlockResourceMeterExtension.prepare((), &origin, &call, &info, 0),
        Err(InvalidTransaction::Custom(STALE_RESOURCE_STATE).into())
      );

      let mut prepass = pallet_deos_actors::BlockResourceState::new(1);
      assert_eq!(
        prepass.begin_prepass(BlockResourceBudgetValue::get()),
        Ok(())
      );
      pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(prepass);
      assert_eq!(
        BlockResourceMeterExtension.prepare((), &origin, &call, &info, 0),
        Err(InvalidTransaction::Custom(RESOURCE_RESERVATION_REJECTED).into())
      );

      pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(external_state(1));
      info.call_weight = Weight::MAX;
      assert_eq!(
        BlockResourceMeterExtension.prepare((), &origin, &call, &info, 0),
        Err(InvalidTransaction::ExhaustsResources.into())
      );
    });
  }

  #[test]
  fn prepare_uses_frozen_state_not_the_configured_budget() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let mut state = pallet_deos_actors::BlockResourceState::new(1);
      assert_eq!(
        state.begin_prepass(pallet_deos_actors::BlockResourceBudget::fail_closed(
          Weight::MAX
        )),
        Ok(())
      );
      assert_eq!(state.open_external_phase(), Ok(()));
      pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(state);
      let (call, info) = remark();
      assert!(
        info
          .total_weight()
          .all_lte(BlockResourceBudgetValue::get().limits().user_base_turn())
      );
      assert_eq!(
        BlockResourceMeterExtension.prepare((), &RuntimeOrigin::none(), &call, &info, 0),
        Err(InvalidTransaction::ExhaustsResources.into())
      );
      assert_eq!(
        pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get(),
        Some(state)
      );
    });
  }

  #[test]
  fn admission_matches_check_weight_for_decoded_and_copied_bytes() {
    for call in [
      RuntimeCall::System(frame_system::Call::remark {
        remark: vec![1; 4096],
      }),
      RuntimeCall::System(frame_system::Call::apply_authorized_upgrade {
        code: vec![1; 4096],
      }),
    ] {
      crate::tests::common::seeded_test_ext().execute_with(|| {
        System::set_block_number(1);
        pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(external_state(1));
        // Isolate decoding from the upgrade's much larger execution weight.
        let (_, info) = remark();
        let origin = RuntimeOrigin::signed(crate::tests::common::ALICE);
        let len = call.encoded_size() + 100;
        let before = System::block_weight().total();
        assert_eq!(
          frame_system::CheckWeight::<Runtime>::new()
            .prepare(len as u32, &origin, &call, &info, len),
          Ok(())
        );
        let expected = System::block_weight().total().saturating_sub(before);
        let pre = BlockResourceMeterExtension
          .prepare((), &origin, &call, &info, len)
          .expect("test remark fits the unfrozen remainder"); // deos-bypass: panic-owner — bounded remark fixture in the test ExternalPhase.
        let usage = || {
          pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get()
            .expect("test dispatch retains resource state") // deos-bypass: panic-owner — both test observations follow successful prepare.
            .usage()
            .user_dispatch_used()
        };
        assert_eq!(usage(), expected);
        let post = PostDispatchInfoOf::<RuntimeCall> {
          actual_weight: Some(Weight::zero()),
          ..Default::default()
        };
        assert_eq!(
          BlockResourceMeterExtension::post_dispatch_details(pre, &info, &post, len, &Ok(())),
          Ok(Weight::zero())
        );
        assert_eq!(usage(), expected.saturating_sub(info.total_weight()));
      });
    }
  }

  #[test]
  fn admission_and_reclaim_preserve_frame_base_and_encoded_length() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let (call, info) = remark();
      let len = 33usize;
      let charged = frame_system::extrinsic_pre_dispatch_weight::<Runtime>(
        &RuntimeBlockWeights::get(),
        &info,
        len,
      );
      let overhead = RuntimeBlockWeights::get()
        .get(info.class)
        .base_extrinsic
        .saturating_add(System::decode_extrinsic_weight(len))
        .saturating_add_proof_size(len as u64);
      for limit in [
        charged,
        charged.saturating_sub(Weight::from_parts(1, 0)),
        charged.saturating_sub(Weight::from_parts(0, 1)),
      ] {
        assert!(
          info.total_weight().all_lte(limit),
          "dispatch alone fits every witness"
        );
        let actor_base = limit / 2;
        let budget = pallet_deos_actors::BlockResourceLimits::new(
          Weight::zero(),
          limit,
          actor_base,
          limit.saturating_sub(actor_base),
        )
        .expect("floor/remainder split") // deos-bypass: panic-owner — test derives exact half and remainder from one finite limit.
        .into_budget()
        .expect("bounded synthetic budget"); // deos-bypass: panic-owner — test pairs finite Shared Economic capacity with zero Actor Control.
        let mut state = pallet_deos_actors::BlockResourceState::new(1);
        assert_eq!(state.begin_prepass(budget), Ok(()));
        assert_eq!(state.open_external_phase(), Ok(()));
        pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(state);
        let reservation =
          BlockResourceMeterExtension.prepare((), &RuntimeOrigin::none(), &call, &info, len);
        if limit != charged {
          assert_eq!(
            reservation,
            Err(InvalidTransaction::ExhaustsResources.into())
          );
          assert_eq!(
            pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get(),
            Some(state)
          );
          continue;
        }
        let reserved = pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get()
          .expect("successful prepare retains state"); // deos-bypass: panic-owner — exact-fit test requires prepare to retain the supplied current-block state.
        assert_eq!(reserved.usage().user_dispatch_used(), charged);
        let post_info = PostDispatchInfoOf::<RuntimeCall> {
          actual_weight: Some(Weight::zero()),
          pays_fee: polkadot_sdk::frame_support::dispatch::Pays::Yes,
        };
        assert_eq!(
          BlockResourceMeterExtension::post_dispatch_details(
            reservation.expect("exact envelope fits"), // deos-bypass: panic-owner — test sets the envelope to the exact SDK charge and asserts its retained reservation.
            &info,
            &post_info,
            len,
            &Err(polkadot_sdk::sp_runtime::DispatchError::Other(
              "failed dispatch"
            )),
          ),
          Ok(Weight::zero())
        );
        let settled = pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get()
          .expect("settlement retains state"); // deos-bypass: panic-owner — preceding successful post-dispatch writes the current-block state.
        assert_eq!(settled.usage().user_dispatch_used(), overhead);
        assert_eq!(settled.outstanding_reservations(), 0);
      }
    });
  }

  /// Resource-policy §2 requires all non-Actor fixed/context work to share one system
  /// quarter-block ceiling. This witnesses the reproduced reference configuration exceeding it, so
  /// the deviation stays exactly as recorded instead of drifting while P28-19 owns the correction.
  #[test]
  fn fixed_envelope_excess_over_the_normative_system_quarter_is_exactly_reproduced() {
    let maximum = BlockResourceBudgetValue::get().maximum_block();
    let quarter = Weight::from_parts(maximum.ref_time() / 4, maximum.proof_size() / 4);
    assert_eq!(quarter, Weight::from_parts(500_000_000_000, 2_621_440));
    let fixed = BlockResourceBudgetValue::get().fixed_envelope();
    assert_eq!(fixed, Weight::from_parts(1_090_309_152_836, 2_988_132));
    let excess = Weight::from_parts(
      fixed.ref_time().saturating_sub(quarter.ref_time()),
      fixed.proof_size().saturating_sub(quarter.proof_size()),
    );
    assert_eq!(excess, Weight::from_parts(590_309_152_836, 366_692));
    assert!(
      fixed.any_gt(quarter),
      "the configured envelope still exceeds the normative quarter; P28-19 owns the correction"
    );
    // Grant the entire currently declared DMP and XCMP components for free, just to
    // find an optimistic bound on a replacement. Keep old MQ service reserved.
    let without_inbound = fixed
      .checked_sub(&crate::configs::DmpFixedWeight::get())
      .and_then(|fixed| fixed.checked_sub(&crate::configs::XcmpRegisteredFixedWeight::get()))
      .unwrap();
    assert_eq!(
      without_inbound,
      Weight::from_parts(886_792_844_836, 2_980_119)
    );
    assert!(without_inbound.ref_time() > quarter.ref_time());
    assert!(without_inbound.proof_size() > quarter.proof_size());
    eprintln!(
      "quarter={quarter:?} fixed={fixed:?} without_inbound={without_inbound:?} mq={:?} governance={:?}",
      crate::configs::MessageQueueServiceWeight::get(),
      crate::configs::GovernanceFixedWeight::get(),
    );
  }

  #[test]
  fn narrowing_terminal_work_alone_does_not_close_the_quarter() {
    use crate::configs::{
      DmpFixedWeight, GovernanceFixedWeight, XcmpRegisteredFixedWeight,
      governance_config::{
        MaxGovernanceExpiringAccountsPerBlock, MaxGovernanceMaturingProposalsPerBlock,
        MaxGovernancePendingEnactmentsPerBlock,
      },
    };
    use pallet_governance::WeightInfo;
    type W = crate::weights::pallet_governance::SubstrateWeight<Runtime>;

    let budget = BlockResourceBudgetValue::get();
    let maximum = budget.maximum_block();
    let quarter = Weight::from_parts(maximum.ref_time() / 4, maximum.proof_size() / 4);
    // Remove all Governance and inbound declarations only for the comparison. Old MQ stays in.
    let retained = budget
      .fixed_envelope()
      .checked_sub(&DmpFixedWeight::get())
      .and_then(|fixed| fixed.checked_sub(&XcmpRegisteredFixedWeight::get()))
      .and_then(|fixed| fixed.checked_sub(&GovernanceFixedWeight::get()))
      .unwrap();
    let room = quarter.checked_sub(&retained).unwrap();
    assert_eq!(room, Weight::from_parts(135_611_466_000, 1_071_341));

    let common = W::service_pending_enactments(MaxGovernancePendingEnactmentsPerBlock::get())
      + W::service_epoch_catch_up();
    let maturity =
      common + W::service_maturing_proposals(MaxGovernanceMaturingProposalsPerBlock::get());
    let expiry =
      common + W::service_expiring_accounts(MaxGovernanceExpiringAccountsPerBlock::get());
    assert!(maturity.ref_time() > room.ref_time() && maturity.proof_size() > room.proof_size());
    assert!(expiry.ref_time() <= room.ref_time() && expiry.proof_size() > room.proof_size());

    // Use the documented fresh-state 16-touch screen as a counterfactual, not an installed
    // service limit or a sound proof tariff for the original finalized index.
    let screened_terminal = common + W::service_finalized_proposal_outcomes(16);
    assert!(screened_terminal.all_lte(room));
    eprintln!(
      "governanceContextRoom={room:?} maturity={maturity:?} expiry={expiry:?} terminal16={screened_terminal:?}"
    );
  }

  #[test]
  fn governance_vote_proof_charge_limits_frozen_shared_usage()
  -> Result<(), TransactionValidityError> {
    use polkadot_sdk::sp_runtime::traits::ExtensionPostDispatchWeightHandler;
    crate::tests::common::seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      let budget = BlockResourceBudgetValue::get();
      assert_eq!(ACTOR_CONTROL_RATIO, (1, 3));
      assert_eq!(budget.maximum_block().proof_size(), 10_485_760);
      assert_eq!(budget.fixed_envelope().proof_size(), 2_988_132);
      let shared = budget.limits().shared_economic();
      assert_eq!(shared.proof_size(), 4_998_419);
      let call = RuntimeCall::Governance(pallet_governance::Call::cast_vote {
        domain: 101,
        item_id: 110,
        vote: pallet_governance::ProposalVoteKind::Approve,
      });
      let mut info = call.get_dispatch_info();
      assert_eq!(info.call_weight.proof_size(), 656_094);
      info.extension_weight = BlockResourceMeterExtension.weight(&call);
      let len = call.encoded_size();
      let charged = frame_system::extrinsic_pre_dispatch_weight::<Runtime>(
        &RuntimeBlockWeights::get(),
        &info,
        len,
      );
      let ceiling = shared.proof_size() / charged.proof_size();
      assert_eq!(ceiling, 7);
      assert!(charged.saturating_mul(ceiling + 1).ref_time() <= shared.ref_time());
      assert!(charged.saturating_mul(ceiling + 1).proof_size() > shared.proof_size());
      // Policy algebra only; no alternate budget or fixed-prefix credit is installed.
      let maximum_proof = budget.maximum_block().proof_size();
      let policy_shared_upper = maximum_proof - maximum_proof / 3;
      assert!(shared.proof_size() <= policy_shared_upper);
      assert_eq!(policy_shared_upper / info.call_weight.proof_size(), 10);
      pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(external_state(1));
      let mut post = PostDispatchInfoOf::<RuntimeCall>::default();
      post.set_extension_weight(&info);
      for completed in 1..=ceiling {
        let reservation = BlockResourceMeterExtension.prepare(
          (),
          &RuntimeOrigin::signed(crate::tests::common::ALICE),
          &call,
          &info,
          len,
        )?;
        assert_eq!(
          BlockResourceMeterExtension::post_dispatch_details(
            reservation,
            &info,
            &post,
            len,
            &Err(polkadot_sdk::sp_runtime::DispatchError::Other("projection")),
          ),
          Ok(Weight::zero())
        );
        let state = pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get()
          .ok_or(InvalidTransaction::Custom(MISSING_RESOURCE_STATE))?;
        assert_eq!(
          state.usage().user_dispatch_used(),
          charged.saturating_mul(completed)
        );
        assert_eq!(state.outstanding_reservations(), 0);
        assert_eq!(state.budget(), Ok(budget));
      }
      let before = pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get();
      assert_eq!(
        BlockResourceMeterExtension.prepare(
          (),
          &RuntimeOrigin::signed(crate::tests::common::ALICE),
          &call,
          &info,
          len,
        ),
        Err(InvalidTransaction::ExhaustsResources.into())
      );
      assert_eq!(
        pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get(),
        before
      );
      Ok(())
    })
  }

  #[test]
  fn settlement_reclaims_valid_actual_and_rejects_lost_reservation_authority() {
    crate::tests::common::seeded_test_ext().execute_with(|| {
      System::set_block_number(1);
      pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(external_state(1));
      let (call, info) = remark();
      let origin = RuntimeOrigin::none();
      let reservation = BlockResourceMeterExtension
        .prepare((), &origin, &call, &info, 0)
        .expect("current ExternalPhase must admit one remark"); // deos-bypass: panic-owner — production budget fit is covered by the maximum signed-call integration test.
      let reserved = pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get()
        .expect("prepare retains state"); // deos-bypass: panic-owner — successful prepare writes authoritative state.
      assert_eq!(reserved.outstanding_reservations(), 1);
      assert_eq!(
        reserved.usage().user_dispatch_used(),
        frame_system::extrinsic_pre_dispatch_weight::<Runtime>(
          &RuntimeBlockWeights::get(),
          &info,
          0,
        ),
      );

      let actual = PostDispatchInfoOf::<RuntimeCall> {
        actual_weight: Some(Weight::zero()),
        pays_fee: polkadot_sdk::frame_support::dispatch::Pays::Yes,
      };
      assert_eq!(
        BlockResourceMeterExtension::post_dispatch_details(reservation, &info, &actual, 0, &Ok(())),
        Ok(Weight::zero())
      );
      let settled = pallet_deos_actors::CurrentBlockResourceState::<Runtime>::get()
        .expect("settlement retains state"); // deos-bypass: panic-owner — successful settlement writes authoritative state.
      assert_eq!(settled.outstanding_reservations(), 0);
      assert_eq!(
        settled.usage().user_dispatch_used(),
        RuntimeBlockWeights::get().get(info.class).base_extrinsic,
      );

      let lost = BlockResourceMeterExtension
        .prepare((), &origin, &call, &info, 0)
        .expect("second reservation fits after reclaim"); // deos-bypass: panic-owner — preceding settlement retains only base overhead, leaving room for another remark.
      pallet_deos_actors::CurrentBlockResourceState::<Runtime>::put(external_state(1));
      assert_eq!(
        BlockResourceMeterExtension::post_dispatch_details(lost, &info, &actual, 0, &Ok(())),
        Err(InvalidTransaction::Custom(RESOURCE_SETTLEMENT_REJECTED).into())
      );
    });
  }
}
