//! Fund ordinary voters from the unmodified dev preset; carry actual sealed parents forward.
use super::*;

pub(super) fn signed_prefix<'a>(
  owner: &sr25519::Pair,
  voters: impl Iterator<Item = &'a sr25519::Pair>,
) -> (Storage, Header) {
  let author = AccountId::from(owner.public());
  let mut storage = reference_genesis_storage(&[]);
  let mut parent = parent_header_for(storage.clone(), &[], 0);
  let mut nonce = 0;
  let mut participants = BTreeSet::new();
  let stake = RuntimeCall::Staking(pallet_staking::Call::stake {
    asset_id: DOMAIN,
    amount: 1000,
  });
  for voter in std::iter::once(None).chain(voters.map(Some)) {
    let number = *parent.number() + 1;
    let who = AccountId::from(voter.unwrap_or(owner).public());
    assert!(participants.insert(who.clone()));
    let (native, asset, receipt) = TestExternalities::new(storage.clone()).execute_with(|| {
      let receipt = Staking::staked_asset_id(DOMAIN).unwrap();
      assert_eq!(Assets::balance(receipt, &who), 0);
      assert_eq!(System::account_nonce(&author), nonce);
      if voter.is_some() {
        assert_eq!(System::account_nonce(&who), 0);
      }
      (
        Balances::free_balance(&who),
        Assets::balance(DOMAIN, &who),
        receipt,
      )
    });
    // Test funding for one stake, up to two paid ballots, and a live native account.
    let allowance = 6 * EXISTENTIAL_DEPOSIT;
    let send_native =
      RuntimeCall::Balances(polkadot_sdk::pallet_balances::Call::transfer_keep_alive {
        dest: MultiAddress::Id(who.clone()),
        value: allowance,
      });
    let send_asset = RuntimeCall::Assets(polkadot_sdk::pallet_assets::Call::transfer {
      id: DOMAIN,
      target: MultiAddress::Id(who.clone()),
      amount: 1100,
    });
    let script = match voter {
      Some(pair) => vec![
        (owner, nonce, &send_native),
        (owner, nonce + 1, &send_asset),
        (pair, 0, &stake),
      ],
      None => vec![(owner, nonce, &stake)],
    };
    let block = author_complete_block_after_with_context(
      storage,
      &[],
      &parent,
      number,
      UserDemand::ActorOnly,
      owner,
      nonce,
      &BTreeMap::new(),
      &script,
      inherent_data_for(&parent, number),
    );
    assert_eq!(block.metrics.user_calls as usize, script.len());
    let sealed = assert_complete_block_replays_with_aura(&block);
    assert_eq!(*sealed.parent_hash(), parent.hash());
    parent = sealed;
    storage = block.post_state;
    nonce += if voter.is_some() { 2 } else { 1 };
    TestExternalities::new(storage.clone()).execute_with(|| {
      assert_eq!(System::account_nonce(&author), nonce);
      assert_eq!(
        Assets::balance(receipt, &who),
        1000,
        "stake receipt at block {number}"
      );
      if voter.is_some() {
        assert_eq!(Assets::balance(DOMAIN, &who), asset + 100);
        assert_eq!(System::account_nonce(&who), 1);
        assert!(Balances::free_balance(&who) < native + allowance);
        assert!(Balances::free_balance(&who) >= EXISTENTIAL_DEPOSIT);
      } else {
        assert_eq!(Assets::balance(DOMAIN, &who), asset - 1000);
      }
    });
  }
  println!(
    "ORDINARY_SIGNED_FUNDING start=1 end={} voters={} authorNonce={nonce} root={:?}",
    parent.number(),
    participants.len() - 1,
    parent.state_root()
  );
  (storage, parent)
}

#[test]
fn fresh_voter_funding_and_staking_feed_signed_admission() {
  let owner = Sr25519Keyring::Alice.pair();
  let fresh = Sr25519Keyring::numeric(0);
  let endowed = Sr25519Keyring::Bob.pair();
  let (storage, funded) = signed_prefix(&owner, [&fresh, &endowed].into_iter());
  assert_eq!(*funded.number(), 3);
  let (storage, admitted) = signed_admission_prefix(storage, funded, &owner);
  assert_eq!(*admitted.number(), 5);
  let mut ext = TestExternalities::new(storage);
  assert_construction_parent_matches_state(&mut ext, &admitted);
  ext.execute_with(|| assert_eq!(System::account_nonce(AccountId::from(owner.public())), 14));
}
