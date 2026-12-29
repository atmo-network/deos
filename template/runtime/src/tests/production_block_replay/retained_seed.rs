//! Retained TOP snapshots carry their own phase, header and runtime identity.
//! Only the historical birth and churn recipes require a four-watch Contract.

use super::*;
use codec::DecodeAll;
use pallet_deos_actors::{
  ActorContract, ActorContractOf, FundingSourcePolicy, OnUnfunded, ParkedBalanceActivationError,
  ParkedBalanceActivationOf, ParkedBalanceRule,
};
use serde_json::Value;

pub(super) fn manifest(variable: &str, count: usize) -> Vec<Value> {
  let path = std::env::var(variable).expect("exact seed manifest");
  let seeds: Vec<Value> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
  assert_eq!(seeds.len(), count);
  seeds
}

fn bytes(value: &Value) -> Vec<u8> {
  let encoded = value.as_str().unwrap();
  assert!(encoded.len().is_multiple_of(2));
  (0..encoded.len())
    .step_by(2)
    .map(|at| u8::from_str_radix(&encoded[at..at + 2], 16).unwrap())
    .collect()
}

pub(super) fn load(seed: &Value) -> (Value, Storage) {
  let raw = std::fs::read(seed["path"].as_str().unwrap()).unwrap();
  let digest = polkadot_sdk::sp_io::hashing::sha2_256(&raw)
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect::<String>();
  assert_eq!(digest, seed["sha256"].as_str().unwrap());
  let snapshot: Value = serde_json::from_slice(&raw).unwrap();
  let mut storage = Storage::default();
  for entry in snapshot["entries"].as_array().unwrap() {
    let previous = storage
      .top
      .insert(bytes(&entry["key"]), bytes(&entry["value"]));
    assert!(previous.is_none(), "duplicate TOP key");
  }
  (snapshot, storage)
}

pub(super) fn replay_parent(snapshot: &Value, storage: &Storage) -> (Header, Vec<u8>) {
  let path = std::env::var("DEOS_GOVERNANCE_PVF_WASM").unwrap();
  let code = std::fs::read(path).unwrap();
  let parent = checked_parent(&bytes(&snapshot["header"]), storage, &code).unwrap();
  (parent, code)
}

fn checked_parent(
  mut encoded: &[u8],
  storage: &Storage,
  code: &[u8],
) -> Result<Header, codec::Error> {
  let parent = Header::decode_all(&mut encoded)?;
  if storage.top.get(well_known_keys::CODE).map(Vec::as_slice) != Some(code) {
    return Err("seed CODE mismatch".into());
  }
  Ok(parent)
}

#[test]
fn replay_requires_one_complete_parent_and_matching_code() {
  let parent = Header::new(
    187_469,
    H256::zero(),
    H256::zero(),
    H256::zero(),
    Digest::default(),
  );
  let mut encoded = parent.encode();
  let mut storage = Storage::default();
  assert!(checked_parent(&encoded, &storage, &[1, 2]).is_err());
  storage
    .top
    .insert(well_known_keys::CODE.to_vec(), vec![1, 2]);
  assert_eq!(checked_parent(&encoded, &storage, &[1, 2]).unwrap(), parent);
  assert!(checked_parent(&encoded, &storage, &[1, 3]).is_err());
  encoded.push(0);
  assert!(checked_parent(&encoded, &storage, &[1, 2]).is_err());
}

pub(super) const ASSETS: [u32; 4] = [0x7000_0001, 0x7000_0002, 0x7000_0003, 0x7000_0004];

pub(super) fn contract(
  steps: usize,
) -> Result<ActorContractOf<Runtime>, ParkedBalanceActivationError> {
  let activation = ParkedBalanceActivationOf::<Runtime>::try_from_rules(
    ASSETS
      .map(|asset| ParkedBalanceRule {
        asset: primitives::AssetKind::Local(asset),
        authored_min_delta: 100,
      })
      .into(),
  )?;
  Ok(ActorContract {
    trigger: Trigger::manual(),
    cooldown_blocks: 0,
    window: None,
    steps: vec![
      StepOf::<Runtime> {
        precondition: None,
        task: Task::StopCycle,
        on_error: StepErrorPolicy::AbortCycle,
      };
      steps
    ]
    .try_into()
    .unwrap(),
    on_unfunded: OnUnfunded::Close,
    close_when: None,
    parked_balance_activation: Some(activation),
    funding: FundingSourcePolicy::OwnerOnly,
    auto_close_at_cycle_nonce: None,
  })
}

#[test]
fn historical_seed_recipes_exceed_the_reference_watch_limit() {
  for steps in [1, 12] {
    assert!(matches!(
      contract(steps),
      Err(ParkedBalanceActivationError::TooManyAssets)
    ));
  }
}
