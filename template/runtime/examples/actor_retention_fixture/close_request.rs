//! Request boundary for the wide, finalization and historical retention Close diagnostics.

use deos_runtime::Runtime;
use pallet_deos_actors::{AdmissionCertificateAuthorityProvider, Config};
use std::path::PathBuf;

const UNAVAILABLE: &str =
  "UserAdmissionUnavailable: Close preparation requires current User identity capacity";

pub(super) struct Request {
  pub wasm: Option<Vec<u8>>,
  pub output: Option<PathBuf>,
}

pub(super) struct Selection<'a> {
  path: Option<&'a str>,
  directory: Option<&'a str>,
}

pub(super) fn parse(args: &[String]) -> Result<Selection<'_>, String> {
  let (path, directory) = match args {
    [] => (None, None),
    [flag, path] if flag == "--sdk-wasm" => (Some(path.as_str()), None),
    [flag, path, output] if flag == "--pvf-fixture" => (Some(path.as_str()), Some(output.as_str())),
    _ => return Err("unexpected arguments; use --help".into()),
  };
  if path.is_some() {
    super::ensure_artifact_profile()?;
  }
  Ok(Selection { path, directory })
}

impl Selection<'_> {
  pub(super) fn prepare(self, genesis_only: bool) -> Result<Request, String> {
    let Self { path, directory } = self;
    if !genesis_only {
      // Both configured providers derive this from static runtime bounds and weights.
      // The pallet still checks projected population and creation permission at dispatch.
      type Authority = <Runtime as Config>::AdmissionCertificateAuthority;
      Authority::current()
        .and_then(Authority::user_identity_capacity)
        .filter(|capacity| *capacity <= <Runtime as Config>::MaxActorIdentities::get())
        .ok_or(UNAVAILABLE)?;
    }
    let wasm = path
      .map(std::fs::read)
      .transpose()
      .map_err(|error| format!("cannot read Wasm: {error}"))?;
    let output = directory.map(PathBuf::from);
    if let Some(output) = &output {
      std::fs::create_dir(output)
        .map_err(|error| format!("PVF output must be a new directory: {error}"))?;
    }
    Ok(Request { wasm, output })
  }
}

#[test]
fn close_request_checks_profile_before_io() {
  let native = parse(&[]).unwrap().prepare(false);
  if cfg!(feature = "benchmark-authority-scaffolding") {
    assert!(native.is_ok());
  } else {
    assert_eq!(native.err().unwrap(), UNAVAILABLE);
  }
  assert!(parse(&[]).unwrap().prepare(true).is_ok());
}

// Exercise each real CLI, including its own mode selection and error precedence.
// A missing input distinguishes the dispatch guard from the first file read.
#[cfg(test)]
pub(super) fn check_requests(prefix: &[&str], domain_error: Option<&str>) {
  use super::run_with_args;
  let run = |tail: Vec<String>| {
    run_with_args(
      prefix
        .iter() // deos-bypass: bounded-iter: zero or one fixed example argument
        .map(|arg| (*arg).to_owned())
        .chain(tail)
        .collect(),
    )
  };
  assert_eq!(run_with_args(vec!["--help".into()]), Ok(()));
  assert_eq!(
    run(vec!["--sdk-wasm".into()]).unwrap_err(),
    "unexpected arguments; use --help"
  );
  let refusal = if prefix.is_empty() && !cfg!(feature = "benchmark-authority-scaffolding") {
    Some(UNAVAILABLE)
  } else {
    domain_error
  };
  if let Some(reason) = refusal {
    assert_eq!(run(Vec::new()).unwrap_err(), reason);
  }

  let output = std::env::temp_dir().join(format!("deos-close-request-{}", std::process::id()));
  assert!(!output.exists());
  let missing = output.join("missing.wasm").to_string_lossy().into_owned();
  for args in [
    vec!["--sdk-wasm".into(), missing.clone()],
    vec![
      "--pvf-fixture".into(),
      missing,
      output.to_string_lossy().into_owned(),
    ],
  ] {
    let error = run(args).unwrap_err();
    if let Some(reason) = super::ensure_artifact_profile().err().or(refusal) {
      assert_eq!(error, reason);
    } else {
      assert!(error.starts_with("cannot read Wasm:"), "{error}");
    }
    assert!(!output.exists(), "denied request must not create output");
  }
}
