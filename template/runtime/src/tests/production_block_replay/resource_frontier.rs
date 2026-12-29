//! Bounded native ledger/frontier witness; no capacity or physical-cost claim.
use super::*;

#[test]
fn router_system_first_frontier_ledger_and_next_block() {
  assert_router_frontier(ActorType::System);
}

#[cfg(feature = "benchmark-authority-scaffolding")]
#[test]
fn router_user_first_frontier_ledger_and_next_block() {
  assert_router_frontier(ActorType::User);
}

#[test]
fn router_system_recurring_actors_first_drain() {
  let profile = Baseline {
    class: ActorType::System,
    workload: Workload::RouterFourPredicates,
    recurring: true,
    actors: 128,
    warmup: 0,
    measured: 12,
  };
  let fixture = prepare_baseline(&[], profile);
  let actors = &fixture.actors;
  let mut fifo = VecDeque::new();
  let mut checked = false;
  visit_schedule_campaign(
    &[],
    actors,
    UserDemand::ActorOnly,
    profile.schedule(),
    TransferCampaignWindow {
      first_block: 3,
      blocks: profile.blocks(),
      replay_wasm: false,
    },
    |authored, _, trace| {
      let block = authored.block.header.number;
      inspect_block(
        &[],
        authored,
        &fixture.members,
        &mut fifo,
        (actors.next_control_maximum, actors.next_effect_maximum),
        block == 14,
        StepPosition {
          workload: profile.workload,
          index: 0,
          completes_cycle: true,
        },
      );
      if block != 14 {
        return;
      }
      assert!(authored.metrics.swap_out_steps > 0);
      TestExternalities::new(authored.post_state.clone()).execute_with(|| {
        let head = Actors::service_header().cursor.unwrap().actor_id;
        assert_eq!(fifo.front(), Some(&head));
        let node = Actors::service_nodes(head).unwrap();
        // A populated ring is not a busy eligible frontier: this latch is for B+1.
        assert_eq!(node.eligible_from, block + 1);
        assert_eq!(trace.actors[&head].pending_signal_block, Some(block));
        assert!(Actors::actor_hot(head).unwrap().pending_signal);
        let telemetry = Actors::finalized_block_resource_telemetry().unwrap();
        assert_eq!(telemetry.block_number(), block);
        assert_eq!(
          telemetry.budget(),
          crate::configs::BlockResourceBudgetValue::get()
        );
        assert_router_idle(authored, telemetry.budget().limits().actor_control(), true);
        checked = true;
      });
    },
  );
  assert!(checked);
}

fn manual_router_fixture() -> (BaselineFixture, Workload, u32) {
  let profile = Baseline {
    workload: Workload::RouterFourPredicates,
    ..Baseline::full(ActorType::System, false)
  };
  let length = 12;
  let steps = vec![profile.workload.steps()[0].clone(); length as usize];
  let fixture = prepare_baseline_with_funding(
    &[],
    profile,
    steps.try_into().unwrap(),
    FundingHorizon::CompleteManualCycle,
  );
  (fixture, profile.workload, length)
}

fn manual_router_opening_block() -> (AuthoredBlock, Workload, u32) {
  let (fixture, workload, length) = manual_router_fixture();
  let actors = fixture.actors;
  let parent = parent_header_for(actors.storage.clone(), &[], 2);
  let arm = author_complete_block_after(
    actors.storage,
    &[],
    &parent,
    3,
    UserDemand::ActorOnly,
    &actors.signer,
    0,
    &actors.actor_profiles,
  );
  (arm, workload, length)
}

#[test]
#[ignore = "isolated SDK state-event observation; run without concurrent subscribers"]
fn manual_router_prepass_logical_owners() {
  use pallet_deos_actors::{
    ActorContractHeads, ActorControlLocators, ActorProcesses, ActorSemanticStates,
    ActorUnsignaledControlCells, DeadlineHandles, PendingCheckOwners, ServiceNodes,
  };
  let (arm, _, _) = manual_router_opening_block();
  assert_eq!(arm.metrics.prepass_steps, 40);
  assert_eq!(arm.metrics.non_successful_steps, 0);
  assert_complete_block_replays_natively(&arm, &[]);
  let burn = primitives::ecosystem::actor_ids::BURN_ACTOR_ID;
  let focus = [
    ActorSemanticStates::<Runtime>::hashed_key_for(burn),
    ActorProcesses::<Runtime>::hashed_key_for(burn),
    ServiceNodes::<Runtime>::hashed_key_for(burn),
    DeadlineHandles::<Runtime>::hashed_key_for(burn),
    PendingCheckOwners::<Runtime>::hashed_key_for(burn),
    ActorContractHeads::<Runtime>::hashed_key_for(burn),
    ActorControlLocators::<Runtime>::hashed_key_for(burn),
    ActorUnsignaledControlCells::<Runtime>::hashed_key_for(burn),
  ];
  // Check persistence independently of trace order: only semantic, process and node change.
  for (index, key) in focus.iter().enumerate() {
    assert_eq!(
      arm.pre_state.top.get(key) != arm.post_state.top.get(key),
      index < 3
    );
  }
  replay_prepass(
    &arm,
    |xt| {
      let [
        semantic,
        process,
        node,
        deadline,
        pending,
        _,
        locator,
        unsignaled,
      ] = &focus;
      let validation = [
        ("Exists", locator.as_slice()),
        ("Exists", unsignaled.as_slice()),
        ("Get", semantic.as_slice()),
        ("Get", process.as_slice()),
        ("Get", node.as_slice()),
        ("Get", deadline.as_slice()),
        ("Get", pending.as_slice()),
      ];
      crate::tests::h1_storage_trace::logical_owners(&focus, &validation, || {
        Executive::apply_extrinsic(xt)
      })
    },
    |trace| {
      let m = &arm.metrics;
      let events = polkadot_sdk::sp_io::hashing::blake2_256(&System::events().encode());
      eprintln!(
        "MANUAL_PREPASS_RECEIPT header={:?} events={events:?} steps={:?} control={:?} effect={:?} final_control={:?} final_effect={:?}",
        arm.block.header,
        m.progressed_steps,
        m.prepass_actor_control,
        m.prepass_actor_effect,
        m.actor_control,
        m.actor_effect
      );
      let selected = trace["focus"].as_object().unwrap();
      assert_eq!(selected.len(), focus.len());
      for (name, row) in selected {
        assert_eq!(row["keys_or_prefixes"], 1);
        let published = matches!(
          name.as_str(),
          "Actors.ActorSemanticStates" | "Actors.ActorProcesses" | "Actors.ServiceNodes"
        );
        assert_eq!(
          row["calls"]["Put"].as_u64().unwrap_or(0),
          u64::from(published)
        );
        assert!(trace["owners"][name]["keys_or_prefixes"].as_u64().unwrap() > 1);
      }
      eprintln!("MANUAL_PREPASS_OWNERS {trace}");
    },
  );
}

#[test]
#[ignore = "isolated SDK state-event observation; run without concurrent subscribers"]
fn manual_router_pending_promotion_trace() {
  use pallet_deos_actors::{ActorProcesses, ServiceNodes};
  let (arm, _, _) = manual_router_opening_block();
  assert_eq!(arm.metrics.prepass_steps, 40);
  assert_eq!(arm.metrics.actor_steps, 40);
  assert_complete_block_replays_natively(&arm, &[]);
  let first = arm.metrics.progressed_steps[0].0;
  let last = arm.metrics.progressed_steps[39].0;
  let burn = primitives::ecosystem::actor_ids::BURN_ACTOR_ID;
  // Workload metrics exclude reference Actors. Check the actual callback order.
  TestExternalities::new(arm.post_state.clone()).execute_with(|| {
    let events = System::events();
    let ingress = events
      .iter()
      .position(|e| {
        matches!(e.event,
          RuntimeEvent::Actors(Event::TriggerOccurrenceProcessed {
            actor_id, trigger_family: TriggerFamily::AddressEvent, ..
          }) if actor_id == burn
        )
      })
      .unwrap();
    let swap = events
      .iter()
      .position(|e| {
        matches!(
          e.event,
          RuntimeEvent::DeosRouter(pallet_deos_router::Event::SwapExecuted { .. })
        )
      })
      .unwrap();
    assert!(ingress < swap);
  });
  TestExternalities::new(arm.pre_state.clone()).execute_with(|| {
    assert_eq!(Actors::service_header().cursor.unwrap().actor_id, first);
    assert_ne!(
      Actors::service_nodes(first).unwrap().previous.actor_id,
      burn
    );
    assert!(Actors::service_nodes(burn).is_none());
  });
  for actor in [first, last] {
    for (key, width, stamped) in [
      (ActorProcesses::<Runtime>::hashed_key_for(actor), 13, 17),
      (ServiceNodes::<Runtime>::hashed_key_for(actor), 49, 49),
    ] {
      replay_prepass_key(&arm, &key, |operations| {
        // The first swap's Burn Actor ingress also rewrites the head's previous link.
        let rewired = actor == first && key == ServiceNodes::<Runtime>::hashed_key_for(first);
        assert_eq!(
          Actors::service_nodes(first).unwrap().previous.actor_id,
          burn
        );
        assert_eq!(Actors::service_nodes(burn).unwrap().next.actor_id, first);
        let writes = operations
          .iter()
          .filter(|(method, _, _)| method == "Put")
          .count();
        assert_eq!(writes, 2 + usize::from(rewired), "{operations:?}");
        assert!(
          operations.ends_with(&[
            ("Put".into(), width, false),
            ("Get".into(), width, false),
            ("Get".into(), width, false),
            ("Get".into(), width, false),
            ("Put".into(), stamped, false),
          ]),
          "{operations:?}"
        );
      });
    }
  }
}

#[test]
fn manual_router_opening_import_rolls_back_on_final_root_refusal() {
  let (arm, _, _) = manual_router_opening_block();
  assert_eq!(arm.metrics.prepass_steps, 40);
  assert_eq!(arm.metrics.swap_out_steps, 40);
  assert_eq!(arm.metrics.non_successful_steps, 0);
  super::super::meter_attribution::check_import_pair(&arm);
}

#[test]
fn manual_router_opening_prepass_settlement() {
  use pallet_deos_actors::{
    ProcessResidence, ServiceResidenceKind, WeightInfo as _,
    benchmark_observation::{self, Phase},
  };
  use std::cell::RefCell;
  type W = <Runtime as pallet_deos_actors::Config>::WeightInfo;
  type P = <Runtime as pallet_deos_actors::Config>::StepControlWeight;
  let (arm, workload, length) = manual_router_opening_block();
  let m = &arm.metrics;
  assert_eq!(m.prepass_steps, 40);
  assert_eq!(m.opening_steps, m.prepass_steps);
  assert_eq!(m.swap_out_steps, m.prepass_steps);
  assert_eq!(m.non_successful_steps, 0);

  // Adjacent Prepass samples bracket one settlement. Capture the refused
  // head again in Drain to isolate the last inspection from the 40 successes.
  thread_local! {
    static HEADS: RefCell<Vec<(ActorId, Weight, Weight)>> = const { RefCell::new(Vec::new()) };
  }
  HEADS.with_borrow_mut(Vec::clear);
  benchmark_observation::with_observer(
    |phase, entering| {
      if (phase, entering) == (Phase::PrepassBody, false) {
        HEADS.with_borrow(|heads| assert_eq!(heads.len(), 41));
      }
      if let (
        Phase::HeadAdmission {
          actor,
          meter_remaining: [t, p],
          caller_control: Some([ct, cp]),
          ..
        },
        true,
      ) = (phase, entering)
      {
        HEADS.with_borrow_mut(|heads| {
          assert!(heads.len() < 42);
          heads.push((actor, Weight::from_parts(t, p), Weight::from_parts(ct, cp)));
        });
      }
    },
    || assert_complete_block_replays_natively(&arm, &[]),
  );
  let heads = HEADS.take();
  assert_eq!(m.progressed_steps.len(), 40);
  assert_eq!(heads.len(), 42);
  assert_eq!(heads[40].0, heads[41].0);
  let context = StepControlWeightContext {
    cursor: 0,
    steps_in_fragment: 1,
    opening_tail_chunks: (length - 1).div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK),
    predicate_evaluation_units: workload.predicates(),
  };
  let step = &workload.steps()[0];
  let maximum = P::maximum_control_weight(context, step).unwrap();
  let execution = StepControlExecution {
    phase: StepControlPhase::Opening,
    outcome: StepControlOutcome::Continued,
    placement: StepControlPlacement::Queue,
    task_effect: TaskEffectExecution::Invoked,
    action_fee_collected: false,
  };
  let inner = P::actual_control_weight(context, step, maximum, execution).unwrap();
  let queue = W::service_round_admit_eligible();
  let tail = W::contract_geometry_reconstruct(context.opening_tail_chunks)
    .checked_sub(&W::contract_geometry_reconstruct(0))
    .unwrap();
  let p = context.predicate_evaluation_units;
  let predicates = W::predicate_set_evaluation(p)
    .max(W::predicate_asset_evaluation(p))
    .max(W::predicate_observation_heavy_evaluation(p - 1));
  assert_eq!(
    inner,
    W::current_step_plan_opening_head()
      + tail
      + predicates
      + W::run_progress()
      + queue
      + W::action_invocation_receipt()
  );
  let suffix = W::service_member_retire_interior();
  let inspection = W::service_round_begin_populated()
    + W::service_round_probe_eligible()
    + W::scheduler_actor_state_probe();
  let control = inspection + inner + suffix;
  let effect = crate::configs::actor_config::TmctolTaskEffectWeight::swap_out();
  eprintln!(
    "Opening settlement: first={:?} stop={:?} drain={:?} inner={inner:?} queue={queue:?} control={control:?} prepass={:?}",
    heads[0], heads[40], heads[41], m.prepass_actor_control
  );
  for (pair, &(actor, cursor)) in heads[..41].windows(2).zip(&m.progressed_steps) {
    assert_eq!((pair[0].0, 0), (actor, cursor));
    assert_eq!(pair[0].2.checked_sub(&pair[1].2), Some(control));
    assert_eq!(pair[0].1.checked_sub(&pair[1].1), Some(control + effect));
  }
  assert_eq!(heads[40].2.checked_sub(&heads[41].2), Some(inspection));
  let prefix = W::scheduler_on_initialize_cutoff()
    + W::classify_due_block_deadline()
    + W::classify_due_tick_deadline()
    + W::at_time_trigger_occurrence().max(W::cadenced_trigger_occurrence())
    + W::dependency_scan_source_probe();
  let limits = crate::configs::BlockResourceBudgetValue::get().limits();
  let floor = W::scheduler_on_idle_base() + W::block_resource_finalize();
  assert_eq!(heads[0].2 + prefix + floor, limits.actor_control());
  assert_eq!(heads[0].1, heads[0].2 + limits.actor_base_turn());
  assert_eq!(
    m.prepass_actor_control,
    prefix + control.saturating_mul(40) + inspection
  );
  assert_eq!(m.prepass_actor_effect, effect.saturating_mul(40));
  for (state, kind) in [
    (&arm.pre_state, ServiceResidenceKind::Pending),
    (&arm.post_state, ServiceResidenceKind::Live),
  ] {
    TestExternalities::new(state.clone()).execute_with(|| {
      for &(id, _) in &m.progressed_steps {
        let process = Actors::actor_processes(id).unwrap();
        let node = Actors::service_nodes(id).unwrap();
        assert_eq!(process.residence, Some(ProcessResidence::Service(kind)));
        assert_eq!(node.kind, kind);
        if kind == ServiceResidenceKind::Live {
          assert_eq!(process.last_attempted, Some(3));
          assert_eq!(node.last_considered, 3);
          assert_eq!(Actors::actor_run_state(id).unwrap().cursor, 1);
        } else {
          assert_eq!(process.last_attempted, None);
          assert!(node.last_considered < 3);
          assert!(Actors::actor_run_state(id).is_none());
        }
      }
    });
  }
}

#[test]
fn router_system_manual_wave_actors_first_drain() {
  let (fixture, workload, length) = manual_router_fixture();
  let actors = fixture.actors;
  assert_eq!(actors.actor_ids.len(), 128);
  let mut wave = ManualWave::new(workload, length, &actors.actor_ids);
  let mut fifo = actors.actor_ids.iter().copied().collect::<VecDeque<_>>();
  let mut authority = BTreeMap::new();
  let mut state = actors.storage;
  let mut parent = parent_header_for(state.clone(), &[], 2);
  let mut swaps = 0;
  let mut mixed = false;
  for block in 3..=14 {
    let authored = author_complete_block_after(
      state,
      &[],
      &parent,
      block,
      UserDemand::ActorOnly,
      &actors.signer,
      0,
      &actors.actor_profiles,
    );
    // Block 13 starts at XCMP; the next rotation reaches Actors first.
    let actors_first = block == 14;
    assert_manual_drain_argument(&authored, actors_first);
    let m = &authored.metrics;
    assert_eq!(m.non_successful_steps, 0);
    assert_eq!(m.actor_steps, m.swap_out_steps);
    assert_eq!(m.actor_steps, m.distinct_actors);
    swaps += m.swap_out_steps;
    mixed |= m
      .progressed_steps
      .windows(2)
      .any(|pair| pair[0].1 != pair[1].1);
    let matched = block == 3 || block >= 13;
    // At the later forks every Opening authority is already known.
    if block >= 13 {
      assert_eq!(authority.len(), actors.actor_ids.len());
    }
    let mut check = |arm: &AuthoredBlock,
                     fifo: &mut VecDeque<ActorId>,
                     wave: &mut ManualWave,
                     signed: bool| {
      let m = &arm.metrics;
      let accounting = inspect_block(
        &[],
        arm,
        &fixture.members,
        fifo,
        (actors.next_control_maximum, actors.next_effect_maximum),
        block == 14,
        ExpectedSteps::Manual(wave),
      );
      assert_eq!(accounting["successfulActions"], m.swap_out_steps);
      assert_eq!(accounting["transactionFees"]["count"], m.user_calls);
      TestExternalities::new(arm.post_state.clone()).execute_with(|| {
        for (&id, &index) in &wave.cursors {
          let hot = Actors::actor_hot(id).unwrap();
          assert_eq!(hot.pending_signal, index == 0);
          if index > 0 && index < length {
            assert_eq!(hot.cycle_state, CycleState::Running);
            let run = Actors::actor_run_state(id).unwrap();
            if signed && block == 3 {
              // A fork must not seed the continuing control's authority oracle.
              assert_eq!(run.last_committed_step_block, Some(block));
              assert!(run.eligible_at > block);
            } else {
              let opening = authority.entry(id).or_insert(run.contract_authority);
              assert_eq!(run.contract_authority, *opening);
            }
          } else {
            assert_eq!(hot.cycle_state, CycleState::Idle);
          }
        }
        if matched {
          let head = Actors::service_header().cursor.unwrap();
          let id = head.actor_id;
          let node = Actors::service_nodes(id).unwrap();
          let censored = wave.cursors.values().filter(|&&i| i < length).count();
          eprintln!("Manual Router block={block} signed={signed} calls={} censored={censored} head_cursor={} eligible_from={} last={} block_swaps={}", m.user_calls, wave.cursors[&id], node.eligible_from, node.last_considered, m.swap_out_steps);
          assert_eq!(fifo.front(), Some(&id));
          assert_eq!(fifo.len(), censored);
          assert_eq!(head.generation, fixture.members[&id].generation);
          assert_eq!(node.generation, head.generation);
          assert!(node.eligible_from <= block && node.last_considered < block);
          assert!(!m.progressed_steps.iter().any(|(actor, _)| *actor == id));
          assert!(m.swap_out_steps > 0);
          if block == 3 {
            assert_eq!(m.opening_steps, m.swap_out_steps);
            assert_eq!(wave.cursors[&id], 0);
            assert!(Actors::actor_hot(id).unwrap().pending_signal);
            assert!(Actors::actor_run_state(id).is_none());
          } else {
            assert!(mixed);
            let run = Actors::actor_run_state(id).expect("busy Running head");
            assert!(run.eligible_at <= block && run.last_committed_step_block.unwrap() < block);
          }
          let telemetry = Actors::finalized_block_resource_telemetry().unwrap();
          assert_eq!(telemetry.block_number(), block);
          assert_eq!(telemetry.budget(), crate::configs::BlockResourceBudgetValue::get());
          let control = telemetry.budget().limits().actor_control();
          if signed {
            assert_router_settlement(arm, control, actors_first);
          } else {
            assert_router_idle(arm, control, actors_first);
          }
        }
      });
    };
    if matched {
      // (Signer, recipient). Charlie alone signs remarks. Separate recipients first,
      // then move both swaps off Charlie and vary only the second payer.
      let (charlie, dave, eve, ferdie, stash) = (0, 1, 2, 3, 4);
      let first = (charlie, charlie);
      let mut same_recipient = None;
      let mut signed_control = None;
      let split = &[(eve, stash), (dave, ferdie)][..];
      let opening = [&[][..], &[first, first], split];
      let running = [
        &[][..],
        &[first, first],
        &[first, (charlie, dave)],
        &[first, (dave, dave)],
        &[first, (dave, ferdie)],
        &[(charlie, stash), (dave, ferdie)],
        split,
        &[(eve, stash), (eve, ferdie)],
      ];
      let routes = if block == 3 {
        &opening[..]
      } else {
        &running[..]
      };
      for &swaps in routes {
        let signed = matched_router_demand(
          &authored,
          &parent,
          &actors.actor_profiles,
          swaps,
          actors_first,
        );
        let control_left = crate::configs::BlockResourceBudgetValue::get()
          .limits()
          .actor_control()
          .checked_sub(&signed.metrics.actor_control)
          .unwrap();
        assert_eq!(*signed_control.get_or_insert(control_left), control_left);
        if let [(_, _), (_, recipient)] = swaps {
          let bytes = signed.block.encoded_size();
          let m = &signed.metrics;
          let suffix =
            &signed.block.extrinsics[signed.block.extrinsics.len() - m.user_calls as usize..];
          let overhead = suffix.iter().fold(Weight::zero(), |total, xt| {
            use polkadot_sdk::frame_support::dispatch::DispatchClass;
            total
              .checked_add(&frame_overhead(DispatchClass::Normal, xt.encoded_size()))
              .unwrap()
          });
          let dispatch_net = m.user_dispatch.checked_sub(&overhead).unwrap();
          if *recipient == charlie {
            same_recipient = Some((m.user_calls, bytes, dispatch_net, m.pre_idle_remaining));
          } else {
            let (calls, original_bytes, dispatch, room) = same_recipient.unwrap();
            assert_eq!(m.user_calls, calls);
            // Each swap moved off Charlie leaves another remark nonce below 64.
            let moved = swaps.iter().filter(|(payer, _)| *payer != charlie).count();
            assert_eq!(bytes + moved, original_bytes);
            assert_eq!(dispatch_net, dispatch);
            if moved == 0 {
              assert!(m.pre_idle_remaining.proof_size() < room.proof_size());
            }
          }
        }
        let mut branch = ManualWave {
          workload: wave.workload,
          length,
          cursors: wave.cursors.clone(),
        };
        check(&signed, &mut fifo.clone(), &mut branch, true);
      }
    }
    check(&authored, &mut fifo, &mut wave, false);
    parent = authored.block.header;
    state = authored.post_state;
  }
  assert_eq!(swaps, wave.cursors.values().sum::<u32>());
  eprintln!("Manual Router control: blocks=12 swaps={swaps}");
}

// Observe native Executive import before the cap. Do not invoke the idle tuple again.
fn assert_manual_drain_argument(authored: &AuthoredBlock, actors_first: bool) {
  use pallet_deos_actors::{
    WeightInfo as _,
    benchmark_observation::{self, Phase},
  };
  use std::cell::Cell;
  type W = <Runtime as pallet_deos_actors::Config>::WeightInfo;
  thread_local! {
    static ARGUMENT: Cell<Option<Weight>> = const { Cell::new(None) };
    static HEAD: Cell<Option<Phase>> = const { Cell::new(None) };
  }
  ARGUMENT.set(None);
  HEAD.set(None);
  benchmark_observation::with_observer(
    |phase, entering| {
      if entering
        && ARGUMENT.get().is_some()
        && HEAD.get().is_none()
        && matches!(phase, Phase::HeadAdmission { .. })
      {
        HEAD.set(Some(phase));
      }
      if let (
        Phase::DrainBody {
          argument: [time, proof],
        },
        true,
      ) = (phase, entering)
      {
        assert!(
          ARGUMENT
            .replace(Some(Weight::from_parts(time, proof)))
            .is_none()
        );
      }
    },
    || assert_complete_block_replays_natively(authored, &[]),
  );
  let argument = ARGUMENT
    .take()
    .expect("Executive must invoke Actor Drain exactly once");
  let room = authored.metrics.pre_idle_remaining;
  let xcmp = crate::XcmpQueue::on_idle_weight();
  let floor = W::scheduler_on_idle_base() + W::block_resource_finalize();
  let joint = xcmp.checked_add(&floor).unwrap();
  let surplus = room.checked_sub(&joint).expect("both axes cover J");
  assert_eq!(
    argument,
    if actors_first {
      room
    } else {
      room.checked_sub(&xcmp).unwrap()
    }
  );
  assert!(floor.all_lte(argument));
  if authored.block.header.number == 3 && authored.metrics.user_calls == 0 {
    let Some(Phase::HeadAdmission {
      actor,
      meter_remaining,
      caller_control: Some(caller),
      required_control,
      required_effect,
    }) = HEAD.take()
    else {
      panic!("expected an effectful Drain head after inspection");
    };
    let weight = |[time, proof]: [u64; 2]| Weight::from_parts(time, proof);
    let meter = weight(meter_remaining);
    let control = weight(caller);
    let required = weight(required_control);
    let effect = weight(required_effect);
    eprintln!(
      "Opening Drain head={actor} meter={meter:?} control={control:?} required={required:?} effect={effect:?}"
    );
    let m = &authored.metrics;
    let limits = crate::configs::BlockResourceBudgetValue::get().limits();
    let cap = <Runtime as pallet_deos_actors::Config>::ActorOnIdleReserve::get();
    assert_eq!(meter, argument.min(cap).checked_sub(&floor).unwrap());
    assert_eq!(
      control,
      limits
        .actor_control()
        .checked_sub(&m.prepass_actor_control)
        .unwrap()
        .checked_sub(&floor)
        .unwrap()
    );
    assert_eq!(
      effect,
      crate::configs::actor_config::TmctolTaskEffectWeight::swap_out()
    );
    assert!(required.checked_add(&effect).unwrap().all_lte(meter));
    assert!(
      effect.all_lte(
        limits
          .shared_economic()
          .checked_sub(&m.prepass_actor_effect)
          .unwrap()
      )
    );
    assert!(required.ref_time() <= control.ref_time());
    assert!(required.proof_size() > control.proof_size());
    TestExternalities::new(authored.post_state.clone()).execute_with(|| {
      assert_eq!(Actors::service_header().cursor.unwrap().actor_id, actor);
      assert_manual_opening_owners(actor, required, control);
      assert!(Actors::actor_hot(actor).unwrap().pending_signal);
      assert!(Actors::actor_run_state(actor).is_none());
    });
  }
  eprintln!(
    "Manual Drain import: block={} calls={} joint={joint:?} surplus={surplus:?} argument={argument:?}",
    authored.block.header.number, authored.metrics.user_calls
  );
}

// Reconcile the observed refusal against the retained certificate's winning generated
// terms. These are admission maxima, not a claim that one execution takes every branch.
fn assert_manual_opening_owners(actor: ActorId, required: Weight, available: Weight) {
  use pallet_deos_actors::{ActorContractHeads, OnUnfunded, WeightInfo as _};
  type W = <Runtime as pallet_deos_actors::Config>::WeightInfo;
  let head = ActorContractHeads::<Runtime>::get(actor).unwrap();
  assert_eq!(head.header.trigger, Trigger::manual());
  assert_eq!(head.header.step_count, 12);
  assert_eq!(head.header.window, None);
  assert_eq!(head.header.on_unfunded, OnUnfunded::Close);
  assert!(!head.header.has_close_when);
  assert!(head.header.auto_close_at_cycle_nonce.is_none());
  assert!(head.header.parked_balance_activation.is_none());
  let workload = Workload::RouterFourPredicates;
  // Contract admission sorts this single, duplicate-free clause by SCALE bytes.
  let mut expected = workload.steps()[0].clone();
  let clauses = &mut expected.precondition.as_mut().unwrap().clauses;
  assert_eq!(clauses.len(), 1);
  clauses[0].sort_by_key(Encode::encode);
  assert_eq!(head.first_step, Some(expected));
  let chunks = (head.header.step_count - 1).div_ceil(pallet_deos_actors::MAX_STEPS_PER_TAIL_CHUNK);
  let tail = W::contract_geometry_reconstruct(chunks)
    .checked_sub(&W::contract_geometry_reconstruct(0))
    .unwrap();
  let p = workload.predicates();
  let predicates = W::predicate_set_evaluation(p)
    .max(W::predicate_asset_evaluation(p))
    .max(W::predicate_observation_heavy_evaluation(p - 1));
  let placement = W::service_member_to_deadline_new_key();
  let inspection = W::service_round_begin_populated()
    + W::service_round_probe_eligible()
    + W::scheduler_actor_state_probe();
  let step = W::current_step_plan_suspended_head()
    + tail
    + predicates
    + W::run_progress()
    + placement
    + W::action_invocation_receipt()
    + W::fee_collection();
  assert_eq!(head.first_step_resources.unwrap().control, step);
  assert_eq!(
    required,
    inspection + step + W::service_member_retire_interior()
  );

  // With the prefix fixed, even dropping every other term cannot bridge this gap.
  // Removing the outer retirement alone is therefore not a capacity solution.
  assert!((inspection + placement).proof_size() > available.proof_size());
}

fn matched_router_demand(
  base: &AuthoredBlock,
  parent: &Header,
  profiles: &BTreeMap<ActorId, WorkloadActorProfile>,
  routes: &[(usize, usize)],
  actors_first: bool,
) -> AuthoredBlock {
  use polkadot_sdk::sp_keyring::Sr25519Keyring::{AliceStash, Charlie, Dave, Eve, Ferdie};
  use primitives::AssetKind::{Foreign, Native};
  let participants = [Charlie, Dave, Eve, Ferdie, AliceStash];
  let signers = participants.map(|who| who.pair());
  let payers = participants.map(|who| who.to_account_id());
  let funding = 1u128 << 60;
  TestExternalities::new(base.pre_state.clone()).execute_with(|| {
    for payer in &payers {
      assert_eq!(System::account_nonce(payer), 0);
      assert!(!polkadot_sdk::pallet_assets::Account::<Runtime>::contains_key(FOREIGN, payer));
      assert_eq!(Balances::free_balance(payer), funding);
    }
  });
  let amount_in = super::super::super::common::SWAP_AMOUNT;
  let calls = payers.each_ref().map(|payer| {
    RuntimeCall::DeosRouter(pallet_deos_router::Call::swap {
      from: Native,
      to: Foreign(FOREIGN),
      amount_in,
      min_amount_out: 1,
      recipient: payer.clone(),
      deadline: base.block.header.number + 1,
    })
  });
  let mut prefix = Vec::new();
  let mut swap_counts = [0u32; 5];
  for &(payer, recipient) in routes {
    prefix.push((&signers[payer], swap_counts[payer], &calls[recipient]));
    swap_counts[payer] += 1;
  }
  let swaps = routes.len() as u32;
  let signed = author_complete_block_after_with_context(
    base.pre_state.clone(),
    &[],
    parent,
    base.block.header.number,
    UserDemand::ContinuousShared,
    &signers[0],
    0,
    profiles,
    &prefix,
    base.inherent_data.clone(),
  );
  assert_manual_drain_argument(&signed, actors_first);
  let m = &signed.metrics;
  assert_eq!(
    signed.block.header.parent_hash,
    base.block.header.parent_hash
  );
  assert_eq!(signed.block.header.number, base.block.header.number);
  assert!(m.user_calls > swaps && m.swap_out_steps > 0);
  assert_eq!(m.non_successful_steps, 0);
  assert_eq!(
    m.user_admission_refusal,
    Some(InvalidTransaction::ExhaustsResources.into())
  );
  let split = signed.block.extrinsics.len() - m.user_calls as usize;
  assert_eq!(
    signed.block.extrinsics[..split].encode(),
    base.block.extrinsics.encode()
  );
  assert_eq!(m.prepass_actor_control, base.metrics.prepass_actor_control);
  assert_eq!(m.prepass_actor_effect, base.metrics.prepass_actor_effect);
  assert_eq!(m.prepass_steps, base.metrics.prepass_steps);
  // Opening already stops at the Prepass prefix without signed competition.
  // Only the later Running controls gain additional Drain progress.
  if base.block.header.number == 3 {
    assert_eq!(base.metrics.swap_out_steps, m.prepass_steps);
    assert_eq!(m.progressed_steps, base.metrics.progressed_steps);
  } else {
    assert!(base.metrics.swap_out_steps > m.prepass_steps);
  }
  assert_eq!(m.swap_out_steps, m.prepass_steps);
  assert_eq!(
    m.progressed_steps,
    base.metrics.progressed_steps[..m.prepass_steps as usize]
  );
  let shared = crate::configs::BlockResourceBudgetValue::get()
    .limits()
    .shared_economic()
    .checked_sub(&m.prepass_actor_effect)
    .unwrap()
    .checked_sub(&m.user_dispatch)
    .unwrap();
  let effect = crate::configs::actor_config::TmctolTaskEffectWeight::swap_out();
  assert!(shared.ref_time() >= effect.ref_time() && shared.proof_size() < effect.proof_size());
  let room = base.metrics.pre_idle_remaining;
  let charged = room.checked_sub(&m.pre_idle_remaining).unwrap();
  assert_eq!(charged.ref_time(), m.user_dispatch.ref_time());
  TestExternalities::new(signed.post_state.clone()).execute_with(|| {
    let remarks = m.user_calls - swaps;
    let mut fees = [0u128; 5];
    let mut receipts = [0u32; 5];
    let mut received = [0u128; 5];
    let mut expected = routes.iter();
    for event in System::events() {
      match event.event {
        RuntimeEvent::TransactionPayment(
          polkadot_sdk::pallet_transaction_payment::Event::TransactionFeePaid {
            who,
            actual_fee,
            ..
          },
        ) => {
          let i = payers.iter().position(|p| p == &who).expect("known fee payer");
          fees[i] = fees[i].checked_add(actual_fee).unwrap();
          receipts[i] += 1;
        }
        RuntimeEvent::DeosRouter(pallet_deos_router::Event::SwapExecuted {
          who,
          from,
          to,
          outcome,
        }) => {
          let Some(i) = payers.iter().position(|p| p == &who) else {
            continue;
          };
          assert_eq!((from, to), (Native, Foreign(FOREIGN)));
          assert_eq!(outcome.family, pallet_deos_router::RouteFamily::DirectXyk);
          assert_eq!(outcome.total_amount_in, amount_in);
          assert_eq!(
            outcome.router_fee,
            crate::DeosRouter::calculate_router_fee(amount_in)
          );
          assert!(outcome.recipient_amount_out > 0);
          let &(payer, recipient) = expected.next().expect("unexpected signed swap");
          assert_eq!(i, payer);
          received[recipient] = received[recipient]
            .checked_add(outcome.recipient_amount_out)
            .unwrap();
        }
        _ => {}
      }
    }
    assert_eq!(expected.next(), None);
    let mut expected_receipts = swap_counts;
    expected_receipts[0] += remarks;
    assert_eq!(receipts, expected_receipts);
    for (i, payer) in payers.iter().enumerate() {
      assert_eq!(System::account_nonce(payer), receipts[i]);
      assert_eq!(fees[i] > 0, receipts[i] > 0);
      assert_eq!(Assets::balance(FOREIGN, payer), received[i]);
      assert_eq!(
        Balances::free_balance(payer),
        funding - fees[i] - u128::from(swap_counts[i]) * amount_in,
      );
    }
    eprintln!(
      "Matched Router demand: routes={routes:?} remarks={remarks} fees={fees:?} received={received:?} shared={shared:?}"
    );
  });
  check_drain_headroom(m, room, charged);
  check_signed_proof_corrections(&signed, split, charged);
  signed
}

fn assert_router_idle(authored: &AuthoredBlock, control: Weight, actors_first: bool) {
  use polkadot_sdk::frame_support::traits::IsInherent;
  assert_eq!(authored.metrics.user_calls, 0);
  assert_eq!(authored.metrics.user_dispatch, Weight::zero());
  assert_eq!(authored.block.extrinsics.len(), 3);
  assert!(authored.block.extrinsics.iter().all(Runtime::is_inherent));
  assert_router_settlement(authored, control, actors_first);
}

// Derive the argument from this block's ledger, not a second invocation of the idle tuple.
fn assert_router_settlement(authored: &AuthoredBlock, control: Weight, actors_first: bool) {
  use pallet_deos_actors::WeightInfo as _;
  use polkadot_sdk::{frame_support::traits::PalletsInfoAccess, frame_system};
  type W = <Runtime as pallet_deos_actors::Config>::WeightInfo;
  // Inherent-only finalization can still call PostInherents and OnPoll. The current tuple's
  // zero poll charge is also checked by the final FRAME reconciliation below.
  fn require_unit_hooks<
    T: frame_system::Config<MultiBlockMigrator = (), PostInherents = (), PostTransactions = ()>,
  >() {
  }
  require_unit_hooks::<Runtime>();
  let m = &authored.metrics;
  let pallets = crate::AllPalletsWithSystem::infos();
  let first = pallets
    .iter()
    .cycle()
    .skip(authored.block.header.number as usize % pallets.len())
    .take(pallets.len())
    .find(|p| matches!(p.name, "Actors" | "XcmpQueue"))
    .unwrap();
  assert_eq!(
    first.name,
    if actors_first { "Actors" } else { "XcmpQueue" }
  );
  let xcmp = crate::XcmpQueue::on_idle_weight();
  let argument = if actors_first {
    m.pre_idle_remaining
  } else {
    m.pre_idle_remaining.checked_sub(&xcmp).unwrap()
  };
  let cap = <Runtime as pallet_deos_actors::Config>::ActorOnIdleReserve::get();
  let available = argument.min(cap);
  let control_room = available.min(control.checked_sub(&m.prepass_actor_control).unwrap());
  let floor = W::scheduler_on_idle_base() + W::block_resource_finalize();
  let settled = m
    .actor_control
    .checked_sub(&m.prepass_actor_control)
    .unwrap();
  assert!(floor.all_lte(settled) && settled.all_lte(control_room));
  let effects = m.actor_effect.checked_sub(&m.prepass_actor_effect).unwrap();
  // These profiles run only successful SwapOut Steps. Count phase work independently
  // from events, not by dividing a Weight by the current effect declaration.
  assert_eq!(m.non_successful_steps, 0);
  assert_eq!(m.actor_steps, m.swap_out_steps);
  let idle_swaps = m.swap_out_steps.checked_sub(m.prepass_steps).unwrap();
  let unit = crate::configs::actor_config::TmctolTaskEffectWeight::swap_out();
  assert_eq!(
    m.prepass_actor_effect,
    unit.saturating_mul(m.prepass_steps.into())
  );
  assert_eq!(effects, unit.saturating_mul(idle_swaps.into()));
  eprintln!(
    "Router settlement: block={} calls={} prepass={} drain={idle_swaps} control={settled:?} effects={effects:?} remaining_control={:?}",
    authored.block.header.number,
    m.user_calls,
    m.prepass_steps,
    control.checked_sub(&m.actor_control).unwrap()
  );
  let drain = settled.checked_add(&effects).unwrap();
  assert!(drain.all_lte(available));
  if actors_first {
    assert!(xcmp.all_lte(argument.checked_sub(&drain).unwrap()));
  }
  let before = crate::configs::RuntimeBlockWeights::get()
    .max_block
    .checked_sub(&m.pre_idle_remaining)
    .unwrap();
  assert_eq!(
    System::block_weight().total().checked_sub(&before).unwrap(),
    xcmp.checked_add(&drain).unwrap()
  );
}

fn assert_router_frontier(class: ActorType) {
  let profile = Baseline {
    workload: Workload::RouterFourPredicates,
    ..Baseline::full(class, false)
  };
  let fixture = prepare_baseline(&[], profile);
  let members = fixture.members;
  let actors = fixture.actors;
  let mut fifo = actors.actor_ids.iter().copied().collect::<VecDeque<_>>();
  let mut state = actors.storage;
  let mut parent = parent_header_for(state.clone(), &[], 2);
  let mut first_pending = None;
  let mut rows = Vec::new();
  for block in 3..=4 {
    let authored = author_complete_block_after(
      state,
      &[],
      &parent,
      block,
      UserDemand::ActorOnly,
      &actors.signer,
      0,
      &actors.actor_profiles,
    );
    assert_complete_block_replays_natively(&authored, &[]);
    let accounting = inspect_block(
      &[],
      &authored,
      &members,
      &mut fifo,
      (actors.next_control_maximum, actors.next_effect_maximum),
      false,
      StepPosition {
        workload: profile.workload,
        index: 0,
        completes_cycle: true,
      },
    );
    let ledger = TestExternalities::new(authored.post_state.clone()).execute_with(|| {
        let configured = crate::configs::BlockResourceBudgetValue::get();
        let telemetry = Actors::finalized_block_resource_telemetry().unwrap();
        let budget = telemetry.budget();
        assert_eq!(budget, configured, "no settled-prefix credits in reference provider");
        let maximum = budget.maximum_block();
        let fixed = budget.fixed_envelope();
        let schedulable = maximum.checked_sub(&fixed).unwrap();
        let control = budget.limits().actor_control();
        assert_eq!(telemetry.block_number(), block);
        assert_router_idle(&authored, control, false);
        assert_eq!(control, Weight::from_parts(schedulable.ref_time() / 3, schedulable.proof_size() / 3));
        assert_eq!(control.proof_size(), 2_499_209);
        assert_eq!(maximum.proof_size() / 3 - control.proof_size(), 996_044);
        assert_eq!(control.checked_sub(&telemetry.usage().actor_control_used()).unwrap().proof_size(),
          accounting["controlRemaining"][1].as_u64().unwrap());
        let header = Actors::service_header();
        let head = header.cursor.unwrap();
        let node = Actors::service_nodes(head.actor_id).unwrap();
        assert_eq!(Some(&head.actor_id), fifo.front());
        if block == 3 {
          assert_eq!(authored.metrics.actor_steps, if class == ActorType::System { 50 } else { 44 });
          assert!(node.eligible_from <= block && node.last_considered < block);
          let hot = Actors::actor_hot(head.actor_id).unwrap();
          assert!(hot.pending_signal);
          assert_eq!(hot.cycle_state, CycleState::Idle);
          assert!(Actors::actor_run_state(head.actor_id).is_none());
          first_pending = Some(head.actor_id);
        } else {
          let id = first_pending.unwrap();
          assert!(!fifo.contains(&id), "previous head progresses without retrigger or topup");
          assert_eq!(Actors::actor_identity(id).unwrap().cycle_nonce, 1);
          assert!(!Actors::actor_hot(id).unwrap().pending_signal);
        }
        serde_json::json!({
          "maximum": [maximum.ref_time(), maximum.proof_size()],
          "fixed": [fixed.ref_time(), fixed.proof_size()],
          "fixedComponents": format!("{:?}", crate::configs::FixedBlockWeightComponentsValue::get()),
          "configuredAndFrozen": format!("{budget:?}"),
          "finalizedSnapshot": format!("{telemetry:?}"),
          "liveLedgerAfterFinalization": format!("{:?}", Actors::block_resource_state()),
          "head": head.actor_id, "headNode": format!("{node:?}"),
          "firstPending": first_pending,
          "countCeiling": <Runtime as pallet_deos_actors::Config>::MaxExecutionsPerBlock::get(),
          "scanCeiling": <Runtime as pallet_deos_actors::Config>::MaxQueueEntriesScannedPerBlock::get(),
        })
      });
    rows.push(serde_json::json!({"block": block, "steps": authored.metrics.actor_steps,
        "actors": authored.metrics.distinct_actors, "nonSuccessful": authored.metrics.non_successful_steps,
        "prepassSteps": authored.metrics.prepass_steps,
        "prepassControl": [authored.metrics.prepass_actor_control.ref_time(), authored.metrics.prepass_actor_control.proof_size()],
        "prepassEffect": [authored.metrics.prepass_actor_effect.ref_time(), authored.metrics.prepass_actor_effect.proof_size()],
        "control": [authored.metrics.actor_control.ref_time(), authored.metrics.actor_control.proof_size()],
        "effect": [authored.metrics.actor_effect.ref_time(), authored.metrics.actor_effect.proof_size()],
        "root": format!("{:?}", authored.block.header.state_root), "ledger": ledger, "accounting": accounting}));
    parent = authored.block.header;
    state = authored.post_state;
  }
  let cases = vec![serde_json::json!({"class": format!("{class:?}"), "blocks": rows})];
  println!(
    "ACTOR_FRONTIER_LEDGER_V1 {}",
    serde_json::json!({"nativeOnly": true,
    "identityCapacityModel": cfg!(feature = "benchmark-authority-scaffolding"),
    "notCapacity": true, "cases": cases})
  );
}

#[test]
fn configured_fixed_envelope_has_exact_owner_ledger() {
  use crate::configs::*;
  use polkadot_sdk::frame_support::dispatch::DispatchClass;
  let frame = RuntimeBlockWeights::get();
  let base = frame.get(DispatchClass::Mandatory).base_extrinsic;
  let timestamp = <polkadot_sdk::pallet_timestamp::weights::SubstrateWeight<Runtime> as
    polkadot_sdk::pallet_timestamp::WeightInfo>::set()
    .checked_add(&<polkadot_sdk::pallet_timestamp::weights::SubstrateWeight<Runtime> as
      polkadot_sdk::pallet_timestamp::WeightInfo>::on_finalize()).unwrap();
  let owners = [
    ("frame_block_base", "prefix", frame.base_block),
    (
      "three_mandatory_bases",
      "context/bookkeeping",
      base.checked_mul(3).unwrap(),
    ),
    (
      "message_queue_service",
      "initialization maximum",
      MessageQueueServiceWeight::get(),
    ),
    (
      "xcmp_idle",
      "outstanding idle maximum",
      crate::XcmpQueue::on_idle_weight(),
    ),
    (
      "governance",
      "initialization maximum",
      governance_config::GovernanceFixedWeight::get(),
    ),
    (
      "session_rotation",
      "conditional initialization maximum",
      SessionRotationFixedWeight::get(),
    ),
    ("authorship", "initialization", AuthorshipFixedWeight::get()),
    ("aura", "initialization", AuraFixedWeight::get()),
    (
      "aura_ext",
      "initialization/finalization ownership to qualify",
      AuraExtFixedWeight::get(),
    ),
    (
      "xcm_version_discovery",
      "initialization maximum (discovery only)",
      XcmVersionDiscoveryFixedWeight::get(),
    ),
    ("timestamp", "context plus prepaid finalization", timestamp),
    (
      "parachain_validation",
      "zero separate owner; composition to qualify",
      Weight::zero(),
    ),
    (
      "downward_messages",
      "context maximum",
      DmpFixedWeight::get(),
    ),
    (
      "horizontal_messages",
      "context maximum plus bookkeeping",
      XcmpRegisteredFixedWeight::get(),
    ),
  ];
  let sum = owners
    .iter()
    .fold(Weight::zero(), |a, (_, _, w)| a.checked_add(w).unwrap());
  assert_eq!(sum, FixedBlockWeight::get());
  assert_eq!(sum, Weight::from_parts(1_090_309_152_836, 2_988_132));
  let quarter = Weight::from_parts(
    crate::MAXIMUM_BLOCK_WEIGHT.ref_time() / 4,
    crate::MAXIMUM_BLOCK_WEIGHT.proof_size() / 4,
  );
  assert!(
    sum.any_gt(quarter),
    "known policy mismatch must not become a hidden denominator"
  );
  let without_mq = sum.checked_sub(&MessageQueueServiceWeight::get()).unwrap();
  use governance_config::*;
  type G = crate::weights::pallet_governance::SubstrateWeight<Runtime>;
  let governance_phases = [
    (
      "maturing",
      <G as pallet_governance::WeightInfo>::service_maturing_proposals(
        MaxGovernanceMaturingProposalsPerBlock::get(),
      ),
    ),
    (
      "finalized_outcomes",
      <G as pallet_governance::WeightInfo>::service_finalized_proposal_outcomes(
        MaxGovernanceFinalizedOutcomesPerBlock::get(),
      ),
    ),
    (
      "reward_expiry",
      <G as pallet_governance::WeightInfo>::service_expiring_accounts(
        MaxGovernanceExpiringAccountsPerBlock::get(),
      ),
    ),
  ];
  let phase_max = governance_phases
    .iter()
    .fold(Weight::zero(), |a, (_, w)| a.max(*w));
  let governance_prefix = <G as pallet_governance::WeightInfo>::service_pending_enactments(
    MaxGovernancePendingEnactmentsPerBlock::get(),
  )
  .checked_add(&<G as pallet_governance::WeightInfo>::service_epoch_catch_up())
  .unwrap();
  assert_eq!(
    governance_prefix.checked_add(&phase_max).unwrap(),
    GovernanceFixedWeight::get()
  );
  println!(
    "ACTOR_FIXED_OWNER_LEDGER_V1 {}",
    serde_json::json!({
      "declaredOnly": true, "notActualPrefixOrCapacity": true,
      "total": [sum.ref_time(), sum.proof_size()],
      "quarter": [quarter.ref_time(), quarter.proof_size()],
      "withoutMessageQueue": [without_mq.ref_time(), without_mq.proof_size()],
      "governancePrefix": [governance_prefix.ref_time(), governance_prefix.proof_size()],
      "governancePhaseBoundsNotSum": governance_phases.iter().map(|(name, w)| serde_json::json!({
        "phase": name, "weight": [w.ref_time(), w.proof_size()]
      })).collect::<Vec<_>>(),
      "owners": owners.iter().map(|(name, phase, weight)| serde_json::json!({
        "owner": name, "phase": phase, "weight": [weight.ref_time(), weight.proof_size()]
      })).collect::<Vec<_>>()
    })
  );
}
