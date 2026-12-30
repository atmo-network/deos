//! Direct guest entrypoints under the local SDK executor. No worker or live relay is involved.

use super::*;
use crate::tests::wasm_replay::{ReplayExecutor, replay_block};
use polkadot_sdk::{
  sp_core::traits::{CallContext, CodeExecutor, RuntimeCode, WrappedRuntimeCode},
  sp_externalities::Externalities,
  sp_genesis_builder::PresetId,
  sp_runtime::transaction_validity::TransactionSource,
  sp_state_machine::BasicExternalities,
};

pub(super) struct Guest<'a> {
  wasm: &'a [u8],
  executor: ReplayExecutor,
}

impl<'a> Guest<'a> {
  pub(super) fn new(wasm: &'a [u8]) -> Self {
    Self {
      wasm,
      executor: ReplayExecutor::builder().build(),
    }
  }

  pub(super) fn call(&self, ext: &mut dyn Externalities, method: &str, input: &[u8]) -> Vec<u8> {
    let fetcher = WrappedRuntimeCode(std::borrow::Cow::Borrowed(self.wasm));
    let code = RuntimeCode {
      code_fetcher: &fetcher,
      heap_pages: None,
      hash: BlakeTwo256::hash(self.wasm).encode(),
    };
    let (reply, native) = self.executor.call(
      ext,
      &code,
      method,
      input,
      CallContext::Onchain { import: false },
    );
    assert!(!native, "{method} used native fallback");
    reply.unwrap_or_else(|error| panic!("{method}: {error}"))
  }

  pub(super) fn check_signed_admission(
    &self,
    preset: &str,
    (pre, post, parent, sealed): (&Storage, &Storage, &Header, &Block),
    index: u32,
    signer: &crate::AccountId,
    nonce: crate::Nonce,
  ) -> crate::Balance {
    let number = *sealed.header.number();
    assert_eq!(*sealed.header.parent_hash(), parent.hash());
    assert_eq!(sealed.extrinsics.len(), index as usize + 1);
    let signed = &sealed.extrinsics[index as usize];

    // Both validators get fresh overlays for each state. Never apply validation writes.
    let admission = |state: &Storage, at: H256, nonce| {
      assert_eq!(state.top[well_known_keys::CODE], self.wasm);
      assert!(!state.top.contains_key(well_known_keys::HEAP_PAGES));
      let source = TransactionSource::External;
      let native = externalities_with_bound_code(state.clone()).execute_with(|| {
        assert_eq!(System::account_nonce(signer), nonce);
        Executive::validate_transaction(source, signed.clone(), at)
      });
      let actual = self.call(
        &mut externalities_with_bound_code(state.clone()).ext(),
        "TaggedTransactionQueue_validate_transaction",
        &(source, signed, at).encode(),
      );
      assert_eq!(
        actual,
        native.encode(),
        "{preset} block {number} admission at {at:?}"
      );
      native
    };
    let validity = admission(pre, parent.hash(), nonce).expect("signed transaction accepted");
    assert!(validity.requires.is_empty() && !validity.provides.is_empty());
    assert_eq!(
      admission(post, sealed.header.hash(), nonce.checked_add(1).unwrap()),
      Err(TransactionValidityError::Invalid(InvalidTransaction::Stale)),
      "{preset} block {number} included transaction"
    );
    externalities_with_bound_code(post.clone()).execute_with(|| {
      signed_assets::signed_receipt(&System::events(), index as usize, signer, &Ok(())).1
    })
  }

  pub(super) fn check_signed_block(
    &self,
    preset: &PresetId,
    (pre, post, parent, sealed, data): (Storage, Storage, &Header, Block, InherentData),
    index: u32,
    signer: &crate::AccountId,
    nonce: crate::Nonce,
    case: &str,
  ) {
    let number = *sealed.header.number();
    let fee =
      self.check_signed_admission(preset, (&pre, &post, parent, &sealed), index, signer, nonce);
    // Core imports the block after seal removal. The sealed form is verified
    // independently by the native candidate builder and by validate_block.
    let mut unsealed = sealed.clone();
    unsealed.header.digest_mut().pop().expect("Aura seal");
    let replay = replay_block(pre.clone(), self.wasm, &unsealed.encode(), &data)
      .unwrap_or_else(|error| panic!("{preset} block {number} Core import: {error}"));
    assert_runtime_version_equivalent(&replay.runtime_version);
    assert_eq!(replay.pre_state_root, *parent.state_root());
    assert_eq!(replay.block_hash, unsealed.header.hash());
    assert_eq!(replay.post_state_root, *sealed.header.state_root());
    let (validation_bytes, _) =
      self.check_validation(preset, (pre, post, parent, sealed, data), 0, None);
    println!(
      "{case} preset={preset} block={number} fee={fee} parent={:?} state={:?} validation_bytes={validation_bytes} repeated=stale worker=false",
      replay.pre_state_root, replay.post_state_root,
    );
  }

  /// Replay an intake block through Core, then validate the sealed body with its own proof.
  pub(super) fn check_intake(
    &self,
    preset: &PresetId,
    parent: &Header,
    authored: &AuthoredBlock,
    sealed: &Header,
    downward: u32,
  ) -> (usize, pvf_fixture::Candidate) {
    let replay = replay_authored_block(authored, self.wasm, "message intake");
    assert_eq!(replay.pre_state_root, *parent.state_root());
    let block = Block {
      header: sealed.clone(),
      extrinsics: authored.block.extrinsics.clone(),
    };
    self.check_validation(
      preset,
      (
        authored.pre_state.clone(),
        authored.post_state.clone(),
        parent,
        block,
        authored.inherent_data.clone(),
      ),
      downward,
      None,
    )
  }

  pub(super) fn check_validation(
    &self,
    preset: &PresetId,
    input: (Storage, Storage, &Header, Block, InherentData),
    expected_downward: u32,
    credit: Option<pvf_fixture::FirstCredit<'_>>,
  ) -> (usize, pvf_fixture::Candidate) {
    let (pre, post, parent, sealed, _) = &input;
    for state in [pre, post] {
      assert_eq!(state.top[well_known_keys::CODE], self.wasm);
      assert!(!state.top.contains_key(well_known_keys::HEAP_PAGES));
    }
    let number = *sealed.header.number();
    assert_eq!(*sealed.header.parent_hash(), parent.hash());
    let head = sealed.header.encode();
    let candidate = pvf_fixture::prepare(preset, input, expected_downward, credit).unwrap();
    assert_eq!(candidate.result.head_data.0, head);
    let mut empty = BasicExternalities::new_empty();
    let validated = self.call(&mut empty, "validate_block", &candidate.params.encode());
    assert_eq!(
      validated,
      candidate.result.encode(),
      "{preset} block {number} validation"
    );
    let host = empty.into_storages();
    assert!(host.top.is_empty() && host.children_default.is_empty());
    (validated.len(), candidate)
  }
}
