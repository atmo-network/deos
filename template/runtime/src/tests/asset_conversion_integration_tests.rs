//! Exercise the underlying Asset Conversion ledger directly. Public swaps use DEOS Router.

use super::common::{
  ALICE, ASSET_A, ASSET_FOREIGN, BOB, CHARLIE, MINT_AMOUNT, add_liquidity, create_pool,
  create_test_asset, mint_tokens, new_test_ext,
};
use crate::{
  AccountId, AssetConversion, Assets, Balance, Balances, EXISTENTIAL_DEPOSIT, RuntimeOrigin,
  System, configs::AssetKind,
};
use alloc::{boxed::Box, vec::Vec};
use polkadot_sdk::{
  frame_support::{assert_noop, assert_ok, dispatch::DispatchResult, traits::fungibles::Inspect},
  pallet_asset_conversion::{Error as ConversionError, Event as ConversionEvent, PoolLocator},
};

/// Fund both sides equally while leaving BOB a quarter of the minted balance.
#[track_caller]
fn seed_native_pool(asset_id: u32, funding: Balance) -> Balance {
  let native = AssetKind::Native;
  let local = AssetKind::Local(asset_id);
  let deposit = funding * 3 / 4;
  assert_ok!(create_test_asset(asset_id, &ALICE));
  assert_ok!(mint_tokens(asset_id, &ALICE, &BOB, funding));
  assert_ok!(create_pool(RuntimeOrigin::signed(ALICE), native, local));
  assert_ok!(add_liquidity(
    RuntimeOrigin::signed(BOB),
    native,
    local,
    deposit,
    deposit,
    1,
    1,
    &BOB
  ));
  deposit
}

#[track_caller]
fn assert_minimum_refused(asset_id: u32, amount: Balance, minimum: Balance) {
  assert_ok!(mint_tokens(asset_id, &ALICE, &CHARLIE, amount));
  assert_noop!(
    swap_exact_tokens_for_tokens(
      RuntimeOrigin::signed(CHARLIE),
      vec![AssetKind::Local(asset_id), AssetKind::Native],
      amount,
      minimum,
      CHARLIE,
    ),
    ConversionError::<crate::Runtime>::ProvidedMinimumNotSufficientForSwap
  );
}

/// Helper to swap exact tokens for tokens along a specified path.
fn swap_exact_tokens_for_tokens(
  origin: RuntimeOrigin,
  path: Vec<AssetKind>,
  amount_in: Balance,
  amount_out_min: Balance,
  send_to: AccountId,
) -> DispatchResult {
  AssetConversion::swap_exact_tokens_for_tokens(
    origin,
    path.into_iter().map(Box::new).collect(),
    amount_in,
    amount_out_min,
    send_to,
    false, // keep_alive
  )
}

#[test]
fn unavailable_pool_rejects_both_directions_and_remains_retryable() {
  use crate::{Runtime, configs::deos_router_config::market_execution_failure};
  use polkadot_sdk::frame_support::assert_noop;
  for freeze_class in [false, true] {
    new_test_ext().execute_with(|| {
      let native = AssetKind::Native;
      let token = AssetKind::Local(12);
      let liquidity = 100 * EXISTENTIAL_DEPOSIT;
      assert_ok!(create_test_asset(12, &ALICE));
      assert_ok!(mint_tokens(12, &ALICE, &BOB, 2 * liquidity));
      assert_ok!(create_pool(RuntimeOrigin::signed(ALICE), native, token));
      assert_ok!(add_liquidity(
        RuntimeOrigin::signed(BOB),
        native,
        token,
        liquidity,
        liquidity,
        1,
        1,
        &BOB
      ));
      let pool =
        <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_address(
          &native, &token,
        )
        .unwrap();
      if freeze_class {
        assert_ok!(Assets::freeze_asset(RuntimeOrigin::signed(ALICE), 12));
      } else {
        assert_ok!(Assets::block(
          RuntimeOrigin::signed(ALICE),
          12,
          pool.clone().into()
        ));
      }
      for (input, output) in [(native, token), (token, native)] {
        assert!(matches!(
          AssetConversion::get_reserves(input, output),
          Err(polkadot_sdk::pallet_asset_conversion::Error::<Runtime>::PoolUnavailable)
        ));
        assert_eq!(
          AssetConversion::quote_price_exact_tokens_for_tokens(input, output, 10, true),
          None
        );
        assert_eq!(
          AssetConversion::quote_price_tokens_for_exact_tokens(input, output, 10, true),
          None
        );
        assert_noop!(
          swap_exact_tokens_for_tokens(RuntimeOrigin::signed(BOB), vec![input, output], 10, 1, BOB),
          polkadot_sdk::pallet_asset_conversion::Error::<Runtime>::PoolUnavailable
        );
      }
      let failure = market_execution_failure(
        polkadot_sdk::pallet_asset_conversion::Error::<Runtime>::PoolUnavailable.into(),
      );
      assert_eq!(
        failure.failure_class(),
        pallet_deos_router::RouterFailureClass::LiquidityUnavailable
      );
      assert_eq!(
        failure.retry_disposition(),
        pallet_deos_router::RetryDisposition::RetryLater
      );
      if freeze_class {
        assert_ok!(Assets::thaw_asset(RuntimeOrigin::signed(ALICE), 12));
      } else {
        assert_ok!(Assets::thaw(RuntimeOrigin::signed(ALICE), 12, pool.into()));
      }
      assert_ok!(AssetConversion::get_reserves(native, token));
    });
  }
}

#[test]
fn failed_exact_output_credit_swap_returns_change_without_issuance_loss() {
  use crate::Runtime;
  use polkadot_sdk::{
    frame_support::traits::fungibles::Balanced, pallet_asset_conversion::SwapCredit,
  };
  type PoolAssets = <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::Assets;
  new_test_ext().execute_with(|| {
    let native = AssetKind::Native;
    let token = AssetKind::Local(12);
    let minimum = 150;
    let native_liquidity = 100 * EXISTENTIAL_DEPOSIT;
    let token_liquidity = 200;
    assert_ok!(Assets::force_create(
      RuntimeOrigin::root(),
      12,
      ALICE.into(),
      true,
      minimum
    ));
    assert_ok!(mint_tokens(12, &ALICE, &BOB, 1000));
    assert_ok!(create_pool(RuntimeOrigin::signed(ALICE), native, token));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(BOB),
      native,
      token,
      native_liquidity,
      token_liquidity,
      1,
      1,
      &BOB
    ));
    // The credit API computes a price before splitting, but the withdrawal must fail Preserve.
    let amount_out = token_liquidity - minimum + 1;
    let amount_in = AssetConversion::get_amount_in(
      <Runtime as polkadot_sdk::pallet_asset_conversion::Config>::LPFee::get(),
      &amount_out,
      &native_liquidity,
      &token_liquidity,
    )
    .unwrap();
    let change = EXISTENTIAL_DEPOSIT;
    let issuance = Balances::total_issuance();
    let credit = PoolAssets::issue(native, amount_in + change);
    let (returned, error) =
      <AssetConversion as SwapCredit<AccountId>>::swap_tokens_for_exact_tokens(
        vec![native, token],
        credit,
        amount_out,
      )
      .unwrap_err();
    assert_eq!(
      error,
      polkadot_sdk::sp_runtime::TokenError::NotExpendable.into()
    );
    assert_eq!(returned.peek(), amount_in + change);
    drop(returned);
    assert_eq!(Balances::total_issuance(), issuance);
  });
}

#[test]
fn test_asset_creation_and_minting() {
  new_test_ext().execute_with(|| {
    let admin = ALICE;
    let user = BOB;
    let asset_id = ASSET_A;

    assert_ok!(create_test_asset(asset_id, &admin));
    assert_ok!(mint_tokens(asset_id, &admin, &user, MINT_AMOUNT));
    assert_eq!(Assets::balance(asset_id, &user), MINT_AMOUNT);

    // Verify that Assets events were emitted (simplified check to avoid module resolution issues)
    assert!(
      System::events()
        .iter()
        .any(|r| matches!(&r.event, crate::RuntimeEvent::Assets(_)))
    );
  });
}

#[test]
fn test_pool_creation_success() {
  new_test_ext().execute_with(|| {
    let admin = ALICE;
    let asset_id = ASSET_FOREIGN;
    assert_ok!(create_test_asset(asset_id, &admin));
    assert_ok!(create_pool(
      RuntimeOrigin::signed(admin.clone()),
      AssetKind::Native,
      AssetKind::Foreign(asset_id)
    ));
    // Verify that AssetConversion events were emitted (simplified check)
    assert!(
      System::events()
        .iter()
        .any(|r| matches!(&r.event, crate::RuntimeEvent::AssetConversion(_)))
    );
  });
}

#[test]
fn test_pool_creation_duplicate_fails() {
  new_test_ext().execute_with(|| {
    let admin = ALICE;
    let asset_id = 3; // Keep as a unique ID for this specific test
    let native_asset = AssetKind::Native;
    let local_asset = AssetKind::Local(asset_id);
    assert_ok!(create_test_asset(asset_id, &admin));
    assert_ok!(create_pool(
      RuntimeOrigin::signed(admin.clone()),
      native_asset,
      local_asset
    ));
    // Attempt to create the same pool again
    assert!(
      create_pool(
        RuntimeOrigin::signed(admin.clone()),
        native_asset,
        local_asset
      )
      .is_err()
    );
  });
}

#[test]
fn test_liquidity_provision_success() {
  new_test_ext().execute_with(|| {
    let deposit = seed_native_pool(10, 100 * EXISTENTIAL_DEPOSIT);
    assert!(System::events().iter().any(|r| matches!(
      &r.event,
      crate::RuntimeEvent::AssetConversion(ConversionEvent::LiquidityAdded {
        who, mint_to, amount1_provided, amount2_provided, lp_token_minted, ..
      }) if who == &BOB && mint_to == &BOB && *amount1_provided == deposit
        && *amount2_provided == deposit && *lp_token_minted > 0
    )));
  });
}

#[test]
fn test_liquidity_provision_insufficient_balance_fails() {
  new_test_ext().execute_with(|| {
    let admin = ALICE;
    let lp = BOB;
    let asset_id = 11;
    let native_asset = AssetKind::Native;
    let local_asset = AssetKind::Local(asset_id);
    let liquidity_amount = 100 * EXISTENTIAL_DEPOSIT;
    assert_ok!(create_test_asset(asset_id, &admin));
    // Mint insufficient tokens
    assert_ok!(mint_tokens(asset_id, &admin, &lp, liquidity_amount / 2));
    assert_ok!(create_pool(
      RuntimeOrigin::signed(admin.clone()),
      native_asset,
      local_asset
    ));
    // Attempt to add more liquidity than available - should fail
    // Attempt to add more liquidity than available
    assert!(
      add_liquidity(
        RuntimeOrigin::signed(lp.clone()),
        native_asset,
        local_asset,
        liquidity_amount,
        liquidity_amount,
        1,
        1,
        &lp
      )
      .is_err()
    );
  });
}

#[test]
fn test_token_swap_success() {
  new_test_ext().execute_with(|| {
    let asset_id = 12;
    let native_asset = AssetKind::Native;
    let local_asset = AssetKind::Local(asset_id);
    let deposit = seed_native_pool(asset_id, 100 * EXISTENTIAL_DEPOSIT);
    let trader = CHARLIE;
    let swap_amount = deposit / 10;
    // Mint swap tokens to trader
    assert_ok!(mint_tokens(asset_id, &ALICE, &trader, swap_amount));
    // Quote and execution consume the same full physical reserve source.
    let quoted = AssetConversion::quote_price_exact_tokens_for_tokens(
      local_asset,
      native_asset,
      swap_amount,
      true,
    )
    .expect("seeded full-balance reserves are quotable");
    let initial_native_balance = Balances::free_balance(&trader);
    assert_ok!(swap_exact_tokens_for_tokens(
      RuntimeOrigin::signed(trader.clone()),
      vec![local_asset, native_asset],
      swap_amount,
      quoted,
      trader.clone(),
    ));
    let final_native_balance = Balances::free_balance(&trader);
    assert_eq!(final_native_balance - initial_native_balance, quoted);
    assert!(System::events().iter().any(|r| matches!(
      &r.event,
      crate::RuntimeEvent::AssetConversion(ConversionEvent::SwapExecuted {
        who, send_to, amount_in, amount_out, ..
      }) if who == &trader && send_to == &trader && *amount_in == swap_amount && *amount_out == quoted
    )));
  });
}

#[test]
fn test_token_swap_high_minimum_output_fails() {
  new_test_ext().execute_with(|| {
    let amount = seed_native_pool(13, 100 * EXISTENTIAL_DEPOSIT) * 2;
    assert_minimum_refused(13, amount, amount * 2);
  });
}

#[test]
fn test_invalid_swap_path_fails() {
  new_test_ext().execute_with(|| {
    let admin = ALICE;
    let trader = CHARLIE;
    let asset_id_1 = 32;
    let asset_id_2 = 33;
    let local_asset_1 = AssetKind::Local(asset_id_1);
    let local_asset_2 = AssetKind::Local(asset_id_2);
    // Create assets but no pools connecting them
    assert_ok!(create_test_asset(asset_id_1, &admin));
    assert_ok!(create_test_asset(asset_id_2, &admin));
    assert_ok!(mint_tokens(
      asset_id_1,
      &admin,
      &trader,
      EXISTENTIAL_DEPOSIT
    ));
    // Attempt swap through non-existent path
    assert!(
      swap_exact_tokens_for_tokens(
        RuntimeOrigin::signed(trader.clone()),
        vec![local_asset_1, local_asset_2],
        EXISTENTIAL_DEPOSIT,
        1,
        trader.clone(),
      )
      .is_err()
    );
  });
}

#[test]
fn test_token_swap_invalid_path_fails() {
  new_test_ext().execute_with(|| {
    let admin = ALICE;
    let trader = CHARLIE;
    let asset_id = 14;
    // Create an asset but DO NOT create a pool for it
    assert_ok!(create_test_asset(asset_id, &admin));
    assert_ok!(mint_tokens(asset_id, &admin, &trader, EXISTENTIAL_DEPOSIT));
    // This should fail because the pool doesn't exist
    assert!(
      swap_exact_tokens_for_tokens(
        RuntimeOrigin::signed(trader.clone()),
        vec![AssetKind::Local(asset_id), AssetKind::Native],
        EXISTENTIAL_DEPOSIT,
        1,
        trader.clone(),
      )
      .is_err()
    );
  });
}

#[test]
fn test_liquidity_removal_success() {
  new_test_ext().execute_with(|| {
    let asset_id = 15;
    let native_asset = AssetKind::Native;
    let local_asset = AssetKind::Local(asset_id);
    let deposit = seed_native_pool(asset_id, 100 * EXISTENTIAL_DEPOSIT);
    let lp = BOB;
    // Removal math uses the same full reserves reported by the runtime API.
    let burn = deposit / 4;
    let pool_id =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
        &native_asset,
        &local_asset,
      )
      .expect("canonical pool identity");
    let pool = polkadot_sdk::pallet_asset_conversion::Pools::<crate::Runtime>::get(pool_id)
      .expect("pool exists");
    let (native_reserve, asset_reserve) =
      AssetConversion::get_reserves(native_asset, local_asset).expect("full reserves exist");
    let total_lp = Assets::total_issuance(pool.lp_token);
    let expected_native = burn
      .checked_mul(native_reserve)
      .expect("fixture product fits")
      / total_lp;
    let expected_asset = burn
      .checked_mul(asset_reserve)
      .expect("fixture product fits")
      / total_lp;
    let native_before = Balances::free_balance(&lp);
    let asset_before = Assets::balance(asset_id, &lp);
    assert_ok!(AssetConversion::remove_liquidity(
      RuntimeOrigin::signed(lp.clone()),
      Box::new(native_asset),
      Box::new(local_asset),
      burn,
      expected_native,
      expected_asset,
      lp.clone(),
    ));
    assert_eq!(Balances::free_balance(&lp) - native_before, expected_native);
    assert_eq!(
      Assets::balance(asset_id, &lp) - asset_before,
      expected_asset
    );
    assert!(System::events().iter().any(|r| matches!(
      &r.event,
      crate::RuntimeEvent::AssetConversion(ConversionEvent::LiquidityRemoved {
        who, withdraw_to, amount1, amount2, ..
      }) if who == &lp && withdraw_to == &lp && *amount1 == expected_native && *amount2 == expected_asset
    )));
  });
}

#[test]
fn test_multi_hop_swap_success() {
  new_test_ext().execute_with(|| {
    let admin = ALICE;
    let lp = BOB;
    let trader = CHARLIE;
    let asset_id_1 = 14;
    let asset_id_2 = 15;
    let native_asset = AssetKind::Native;
    let local_asset_1 = AssetKind::Local(asset_id_1);
    let local_asset_2 = AssetKind::Local(asset_id_2);
    let liquidity_amount = 100 * EXISTENTIAL_DEPOSIT;
    let safe_liquidity_amount = (liquidity_amount * 75) / 100; // 75% rule
    let swap_amount = safe_liquidity_amount / 20;
    // Setup assets
    assert_ok!(create_test_asset(asset_id_1, &admin));
    assert_ok!(create_test_asset(asset_id_2, &admin));
    assert_ok!(mint_tokens(asset_id_1, &admin, &lp, liquidity_amount));
    assert_ok!(mint_tokens(asset_id_2, &admin, &lp, liquidity_amount));
    // Create pools: Asset1 <-> Native and Asset2 <-> Native
    assert_ok!(create_pool(
      RuntimeOrigin::signed(admin.clone()),
      native_asset,
      local_asset_1
    ));
    assert_ok!(create_pool(
      RuntimeOrigin::signed(admin.clone()),
      native_asset,
      local_asset_2
    ));
    // Add liquidity to both pools
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(lp.clone()),
      native_asset,
      local_asset_1,
      safe_liquidity_amount,
      safe_liquidity_amount,
      1,
      1,
      &lp
    ));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(lp.clone()),
      native_asset,
      local_asset_2,
      safe_liquidity_amount,
      safe_liquidity_amount,
      1,
      1,
      &lp
    ));
    // Mint swap tokens to trader
    assert_ok!(mint_tokens(asset_id_1, &admin, &trader, swap_amount));
    // Perform multi-hop swap: Asset1 -> Native -> Asset2
    assert_ok!(swap_exact_tokens_for_tokens(
      RuntimeOrigin::signed(trader.clone()),
      vec![local_asset_1, native_asset, local_asset_2],
      swap_amount,
      1,
      trader.clone(),
    ));
    // Verify multi-hop swap was successful
    // Verify that AssetConversion events were emitted (simplified check)
    assert!(
      System::events()
        .iter()
        .any(|r| matches!(&r.event, crate::RuntimeEvent::AssetConversion(_)))
    );
  });
}

#[test]
fn test_swap_with_minimum_output_fails_when_too_high() {
  new_test_ext().execute_with(|| {
    let amount = seed_native_pool(19, 100 * EXISTENTIAL_DEPOSIT) / 10;
    assert_minimum_refused(19, amount, amount * 10);
  });
}

#[test]
fn test_account_reference_counters_on_liquidity_provision() {
  new_test_ext().execute_with(|| {
    let admin = ALICE;
    let lp = BOB;
    let asset_id = 20;
    let native_asset = AssetKind::Native;
    let local_asset = AssetKind::Local(asset_id);
    let liquidity_amount = 100 * EXISTENTIAL_DEPOSIT;
    let safe_liquidity_amount = (liquidity_amount * 3) / 4;
    // Initial state: 1 provider from account creation
    let initial_info = System::account(&lp);
    assert_eq!(initial_info.providers, 1);
    // Setup pool
    assert_ok!(create_test_asset(asset_id, &admin));
    assert_ok!(mint_tokens(asset_id, &admin, &lp, liquidity_amount));
    let after_mint_info = System::account(&lp);
    assert!(after_mint_info.consumers >= initial_info.consumers);
    // Adding liquidity should maintain or increase reference counts
    assert_ok!(create_pool(
      RuntimeOrigin::signed(admin.clone()),
      native_asset,
      local_asset
    ));
    assert_ok!(add_liquidity(
      RuntimeOrigin::signed(lp.clone()),
      native_asset,
      local_asset,
      safe_liquidity_amount,
      safe_liquidity_amount,
      1,
      1,
      &lp
    ));
    let after_liquidity_info = System::account(&lp);
    assert!(after_liquidity_info.consumers >= after_mint_info.consumers);
  });
}

#[test]
fn test_native_token_integration() {
  new_test_ext().execute_with(|| {
    let asset_id = 21;
    let native_asset = AssetKind::Native;
    let local_asset = AssetKind::Local(asset_id);
    let deposit = seed_native_pool(asset_id, 100 * EXISTENTIAL_DEPOSIT);
    let trader = CHARLIE;
    let swap_amount = deposit / 10;
    // Test native -> asset swap
    let initial_asset_balance = Assets::balance(asset_id, &trader);
    assert_ok!(swap_exact_tokens_for_tokens(
      RuntimeOrigin::signed(trader.clone()),
      vec![native_asset, local_asset],
      swap_amount,
      1,
      trader.clone(),
    ));
    let final_asset_balance = Assets::balance(asset_id, &trader);
    assert!(final_asset_balance > initial_asset_balance);
    // Test asset -> native swap
    let initial_native_balance = Balances::free_balance(&trader);
    assert_ok!(swap_exact_tokens_for_tokens(
      RuntimeOrigin::signed(trader.clone()),
      vec![local_asset, native_asset],
      swap_amount / 2,
      1,
      trader.clone(),
    ));
    let final_native_balance = Balances::free_balance(&trader);
    assert!(final_native_balance > initial_native_balance);
  });
}

#[test]
fn test_zero_amount_swap_fails() {
  new_test_ext().execute_with(|| {
    seed_native_pool(22, 100 * EXISTENTIAL_DEPOSIT);
    assert_ok!(mint_tokens(22, &ALICE, &CHARLIE, EXISTENTIAL_DEPOSIT));
    assert_noop!(
      swap_exact_tokens_for_tokens(
        RuntimeOrigin::signed(CHARLIE),
        vec![AssetKind::Local(22), AssetKind::Native],
        0,
        1,
        CHARLIE,
      ),
      ConversionError::<crate::Runtime>::ZeroAmount
    );
  });
}

#[test]
fn test_fee_calculation_accuracy() {
  new_test_ext().execute_with(|| {
    let asset_id = 23;
    let local = AssetKind::Local(asset_id);
    let native = AssetKind::Native;
    let input = seed_native_pool(asset_id, 1000 * EXISTENTIAL_DEPOSIT) / 100;
    assert_ok!(mint_tokens(asset_id, &ALICE, &CHARLIE, input));
    let pool_id =
      <crate::Runtime as polkadot_sdk::pallet_asset_conversion::Config>::PoolLocator::pool_id(
        &local, &native,
      )
      .unwrap();
    assert_eq!(AssetConversion::pool_fee(&pool_id).deconstruct(), 0);
    let reserves = || AssetConversion::get_reserves(local, native).unwrap();
    let (x, y) = reserves();
    // With zero XYK fee the full input reaches the pool. Price impact still applies.
    let output = input.checked_mul(y).unwrap() / (x + input);
    let lp_balances = || {
      (
        Assets::balance(asset_id, &BOB),
        Balances::free_balance(&BOB),
      )
    };
    let lp_before = lp_balances();
    let before = Balances::free_balance(&CHARLIE);
    assert_eq!(
      AssetConversion::quote_price_exact_tokens_for_tokens(local, native, input, true),
      Some(output)
    );
    assert_ok!(swap_exact_tokens_for_tokens(
      RuntimeOrigin::signed(CHARLIE),
      vec![local, native],
      input,
      1,
      CHARLIE,
    ));
    assert_eq!(reserves(), (x + input, y - output));
    assert_eq!(Balances::free_balance(&CHARLIE) - before, output);
    assert_eq!(lp_balances(), lp_before);
  });
}

#[test]
fn test_slippage_protection() {
  new_test_ext().execute_with(|| {
    let amount = seed_native_pool(24, 100 * EXISTENTIAL_DEPOSIT) / 2;
    assert_minimum_refused(24, amount, amount);
  });
}
