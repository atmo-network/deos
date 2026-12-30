//! Old Parent service and new DMP intake on one authored chain with synthetic relay proofs.
use super::*;
use crate::MessageQueue;
use polkadot_sdk::{
  frame_executive::OnInitializeWithWeightRegistration, pallet_message_queue::Event,
  sp_genesis_builder::PresetId,
};

const EMPTY_PROGRAMS: usize = 384;

fn prior_delivery() -> Vec<InboundDownwardMessage> {
  // Distinguish inexpensive unsuccessful empty programs from successful tagged executions.
  (0..512)
    .map(|i| {
      let instructions = if i < EMPTY_PROGRAMS {
        vec![]
      } else {
        vec![
          UnpaidExecution {
            weight_limit: Unlimited,
            check_origin: None,
          },
          SetTopic([i as u8; 32]),
        ]
      };
      InboundDownwardMessage {
        sent_at: 1,
        msg: VersionedXcm::from(Xcm::<RuntimeCall>(instructions)).encode(),
      }
    })
    .collect()
}

fn processed_prefix() -> usize {
  let mut count = 0;
  for record in System::events() {
    if let RuntimeEvent::MessageQueue(event) = record.event {
      let Event::Processed {
        origin,
        success,
        id,
        ..
      } = event
      else {
        panic!("unexpected MQ event {event:?}")
      };
      assert_eq!(origin, AggregateMessageOrigin::Parent);
      assert_eq!(success, count >= EMPTY_PROGRAMS);
      if success {
        assert_eq!(id.0, [count as u8; 32]);
      }
      count += 1;
    }
  }
  count
}

fn check_ledger(
  block: &AuthoredBlock,
  parent: &Header,
  prior: &[InboundDownwardMessage],
  incoming: &[InboundDownwardMessage],
) -> Weight {
  use polkadot_sdk::frame_support::dispatch::DispatchClass::Mandatory;
  // Isolate the actual registered MQ contribution on a disposable copy. Verify the
  // same queue frontier and the unchanged non-MQ initialization cost in Executive.
  let fresh = || externalities_with_bound_code(block.pre_state.clone());
  let busy = !prior.is_empty();
  let processed = if busy { EMPTY_PROGRAMS + 59 } else { 0 };
  let queued = || {
    MessageQueue::footprint(AggregateMessageOrigin::Parent)
      .storage
      .count
  };
  let remaining = (prior.len() - processed) as u64;
  let mq = fresh().execute_with(|| {
    System::set_block_number(2);
    assert_eq!(queued(), prior.len() as u64);
    let mut expected = System::block_weight();
    let used = <(MessageQueue,) as OnInitializeWithWeightRegistration<Runtime>>::
      on_initialize_with_weight_registration(2);
    expected.accrue(used, Mandatory);
    assert_eq!(System::block_weight(), expected);
    assert_eq!(queued(), remaining);
    assert!(used.all_lte(crate::configs::MessageQueueServiceWeight::get()));
    used
  });
  let xt = &block.block.extrinsics[0];
  let fixed = fresh().execute_with(|| {
    Executive::initialize_block(&context_header(parent, 2));
    let init = System::block_weight();
    assert_eq!(processed_prefix(), processed);
    assert_eq!(queued(), remaining);
    apply_context(xt.clone());
    let context = System::block_weight().total().checked_sub(&init.total()).unwrap();
    let len = xt.encoded_size();
    let overhead = frame_overhead(Mandatory, len);
    let caller = <Runtime as polkadot_sdk::frame_system::Config>::DbWeight::get().reads_writes(5, 4);
    let down = check_downward_registration(33);
    assert_eq!(context, overhead + caller + down);
    let non_queue = init.total().checked_sub(&mq).unwrap();
    let mut expected = init;
    expected.accrue(context, Mandatory);
    assert_eq!(System::block_weight(), expected);
    let pair = mq.checked_add(&context).unwrap();
    let max = crate::MAXIMUM_BLOCK_WEIGHT;
    let quarter = Weight::from_parts(max.ref_time() / 4, max.proof_size() / 4);
    assert_eq!(pair.ref_time() > quarter.ref_time(), busy);
    assert!(pair.proof_size() <= quarter.proof_size());
    println!(
      "PARENT_SERVICE_INTAKE prior={} processed={processed} wire={len} service={mq:?} context={context:?} combined={pair:?}",
      prior.len()
    );
    non_queue
  });
  // The small first arrival appends to the partially consumed page. Compare all
  // original and new bytes after finalization, including individual processed bits.
  externalities_with_bound_code(block.post_state.clone()).execute_with(|| {
    let mut first: Vec<_> = prior.iter().map(|m| m.msg.as_slice()).collect();
    first.push(&incoming[0].msg);
    assert_eq!(processed_prefix(), processed);
    let (count, size) = parent_dmp::assert_parent_page(0, &first, processed);
    let mut total = u64::from(size);
    for (index, body) in incoming.iter().enumerate().skip(1) {
      let (_, size) = parent_dmp::assert_parent_page(index as u32, &[&body.msg], 0);
      total += u64::from(size);
    }
    let queue = MessageQueue::footprint(AggregateMessageOrigin::Parent);
    assert_eq!((queue.pages, queue.ready_pages), (33, 33));
    assert_eq!(
      (queue.storage.count, queue.storage.size),
      (u64::from(count) + 32, total)
    );
  });
  fixed
}

fn replay(preset: &PresetId, genesis: Storage, wasm: &[u8]) {
  let signer = sr25519::Pair::from_seed(&[0; 32]);
  let guest = (!wasm.is_empty()).then(|| guest::Guest::new(wasm));
  let mut fixed = None;
  let arrival = alternating_bodies(33);
  for prior in [vec![], prior_delivery()] {
    let mut storage = genesis.clone();
    let mut parent = parent_header_for(storage.clone(), wasm, 0);
    let mut relay = RelayQueues::default();
    for (number, messages) in [(1, &prior), (2, &arrival)] {
      let data = context_with_hrmp_packets(
        &parent,
        (number, number),
        messages.clone(),
        vec![],
        &mut relay,
        &[],
      );
      let block = author_complete_block_after_with_context(
        storage,
        wasm,
        &parent,
        number,
        UserDemand::ActorOnly,
        &signer,
        0,
        &BTreeMap::new(),
        &[],
        data,
      );
      let RuntimeCall::ParachainSystem(parachain_system::Call::set_validation_data {
        inbound_messages_data,
        ..
      }) = &block.block.extrinsics[0].function
      else {
        panic!("expected context first")
      };
      let (full, tail) = inbound_messages_data.downward_messages.messages();
      assert!(tail.is_empty());
      assert_eq!(full, messages.as_slice());
      if number == 2 {
        let other = check_ledger(&block, &parent, &prior, &arrival);
        assert_eq!(other, *fixed.get_or_insert(other));
      }
      externalities_with_bound_code(block.post_state.clone()).execute_with(|| {
        assert_eq!(
          parachain_system::LastDmqMqcHead::<Runtime>::get().head(),
          relay.downward.head()
        );
      });
      let header = assert_complete_block_replays_with_aura(&block);
      if let Some(guest) = &guest {
        let (bytes, _) = guest.check_intake(preset, &parent, &block, &header, full.len() as u32);
        println!(
          "PARENT_INTAKE_GUEST preset={preset} prior={} block={number} dmp={} validation_bytes={bytes}",
          prior.len(),
          full.len()
        );
      }
      storage = block.post_state;
      parent = header;
    }
  }
}

#[test]
fn parent_service_and_authored_dmp_share_the_block_ledger() {
  for preset in crate::genesis_config_presets::preset_names() {
    replay(&preset, preset_genesis_storage(&[], &preset), &[]);
  }
}

#[test]
#[ignore = "requires DEOS_PRODUCTION_WASM"]
fn parent_service_and_authored_dmp_wasm() {
  let wasm = production_wasm();
  check_wasm_presets(&wasm, |id, genesis| replay(&id.to_owned(), genesis, &wasm));
}
