//! Current-domain signed wide Close through the real SDK caller and optional PVF export.
//! Public native preparation is outside the encoded block; no resource maximum is claimed.

#[path = "actor_retention_fixture/close_request.rs"]
mod close_request;
#[path = "actor_retention_fixture/wide_close.rs"]
mod wide_close_fixture;
use deos_runtime::{Block, Runtime};
use polkadot_sdk::sp_genesis_builder::runtime_decl_for_genesis_builder::GenesisBuilder;
use wide_close_fixture::{ensure_artifact_profile, run};

fn main() -> Result<(), String> {
  run_with_args(std::env::args().skip(1).collect())
}

fn run_with_args(arguments: Vec<String>) -> Result<(), String> {
  if arguments == ["--help"] || arguments == ["-h"] {
    println!(
      "Usage: actor_wide_close [--sdk-wasm PATH | --pvf-fixture PATH NEW_DIR]\n\nClose requires current User identity capacity. Ordinary builds refuse Close before file IO.\nThe native capacity model cannot execute Wasm or export PVF artifacts.\nWith capacity, runs both named presets through current one-watch, twelve-Step wide no-policy signed Close.\nNative public preparation is outside the encoded block; SDK builders and recording/replay\nCore imports compare complete TOP/root and push executor/decode/duplicate rollback.\n--sdk-wasm selects actual Wasm with full version checks and no native fallback.\n--pvf-fixture binds parent code and exports Aura-sealed candidates and complete expected\nresults to a new directory. Worker validation is separate. The old four-watch corpus is\nnot used or modified. This is finite schema/caller acceptance, not complete physical\nresource/tariff, population, public history, live node or relay provenance."
    );
    return Ok(());
  }
  let close_request::Request { wasm, output } = close_request::parse(&arguments)?.prepare(false)?;
  for preset in <Runtime as GenesisBuilder<Block>>::preset_names() {
    run(&preset, wasm.as_deref(), output.as_deref());
  }
  Ok(())
}

#[test]
fn native_fixture_requests_refuse_before_io() {
  close_request::check_requests(&[], None);
}
