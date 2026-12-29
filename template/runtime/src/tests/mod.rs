//! Runtime integration tests for the parachain.

#[cfg(all(test, feature = "runtime-benchmarks"))]
mod actor_control_benchmark;
#[cfg(all(
  test,
  not(feature = "runtime-benchmarks"),
  feature = "benchmark-authority-scaffolding"
))]
mod actor_pipeline_capacity;
#[cfg(all(test, feature = "runtime-benchmarks"))]
mod actor_service_observation;
#[cfg(test)]
mod actor_weight_registry;
#[cfg(test)]
pub(crate) mod actors_design_comparison;
#[cfg(all(test, not(feature = "runtime-benchmarks")))]
mod actors_h1_diagnostic;
#[cfg(test)]
pub mod actors_integration_tests;
#[cfg(test)]
pub mod asset_conversion_integration_tests;
#[cfg(test)]
pub mod asset_registry_integration_tests;
#[cfg(all(test, not(feature = "runtime-benchmarks")))]
mod authorship;
#[cfg(all(test, feature = "runtime-benchmarks"))]
mod authorship_benchmark;
#[cfg(all(
  test,
  feature = "runtime-benchmarks",
  not(feature = "benchmark-authority-scaffolding")
))]
mod authorship_phase_driver;
#[cfg(test)]
pub mod common;
#[cfg(test)]
pub mod deos_router_integration_tests;
#[cfg(test)]
pub mod dispatchability_matrix_tests;
#[cfg(test)]
pub mod economic_metrics;
#[cfg(test)]
pub mod fee_integration_tests;
#[cfg(test)]
pub mod governance_integration_tests;
#[cfg(test)]
mod governance_reward_expiry_witness;
#[cfg(all(test, feature = "runtime-benchmarks", feature = "try-runtime"))]
mod governance_root_carrier;
#[cfg(all(test, not(feature = "runtime-benchmarks")))]
mod h1_geometry;
#[cfg(test)]
pub(crate) mod h1_storage_trace;
#[cfg(test)]
pub mod integrity_tests;
#[cfg(test)]
pub mod load_testing;
#[cfg(test)]
pub mod oracle_integration_tests;
#[cfg(test)]
pub(crate) mod production_block_replay;
#[cfg(test)]
pub mod staking_integration_tests;
#[cfg(test)]
pub mod tmctol_integration_tests;
#[cfg(test)]
pub mod tmctol_invariants;
#[cfg(test)]
pub(crate) mod typed_keys;
#[cfg(test)]
mod wasm_replay;
#[cfg(all(
  test,
  feature = "runtime-benchmarks",
  not(feature = "benchmark-authority-scaffolding")
))]
mod xcm_deposit_benchmark;
