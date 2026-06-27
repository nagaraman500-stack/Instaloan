#![cfg(test)]

use super::*;
use soroban_sdk::{contract, contractimpl, testutils::Address as _, token, Address, Env};

// ---- Mock Borrower for flash loan tests ----

#[contract]
pub struct MockBorrower;

#[contractimpl]
impl MockBorrower {
    /// Simulate an arbitrage: borrow via flash loan, then repay with fee.
    /// All within a single call → atomic.
    pub fn execute_arbitrage(env: Env, fl_contract: Address, token: Address, amount: i128) {
        let fl = FlashLoanClient::new(&env, &fl_contract);

        // 1. Borrow
        fl.flash_loan(&token, &amount, &env.current_contract_address());

        // 2. "Arbitrage" — in a real scenario the borrower would
        //    trade on DEX‑A → DEX‑B for profit here. We just have the tokens.

        // 3. Repay with fee directly (avoids nested auth issues)
        let fee = fl.get_fee();
        let fee_amount = amount * fee / 10000;
        let repay_amount = amount + fee_amount;
        token::Client::new(&env, &token).transfer(
            &env.current_contract_address(),
            &fl_contract,
            &repay_amount,
        );
    }
}

/// BadBorrower: borrows but does NOT repay.
#[contract]
pub struct BadBorrower;

#[contractimpl]
impl BadBorrower {
    pub fn run(env: Env, fl_contract: Address, token: Address, amount: i128) {
        let fl = FlashLoanClient::new(&env, &fl_contract);
        fl.flash_loan(&token, &amount, &env.current_contract_address());
        // No repay → the tokens stay with the BadBorrower
        // In a real tx this would mean the tx succeeded but the pool lost tokens.
        // We test that verify_balance catches this.
    }
}

// ---- Helper to set up a test token ----

fn setup_token<'a>(env: &'a Env, admin: &Address) -> (Address, token::StellarAssetClient<'a>) {
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token_id = sac.address();
    let token_client = token::StellarAssetClient::new(env, &token_id);
    (token_id, token_client)
}

// ---- Tests ----

#[test]
fn test_init() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let contract_id = env.register(FlashLoan, ());
    let client = FlashLoanClient::new(&env, &contract_id);
    client.init(&admin);

    assert_eq!(client.get_fee(), 30);
    assert_eq!(client.get_admin(), admin);
}

#[test]
fn test_set_fee() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let contract_id = env.register(FlashLoan, ());
    let client = FlashLoanClient::new(&env, &contract_id);
    client.init(&admin);

    client.set_fee(&50);
    assert_eq!(client.get_fee(), 50);
}

#[test]
fn test_deposit() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);

    let (token_id, token) = setup_token(&env, &admin);

    let contract_id = env.register(FlashLoan, ());
    let client = FlashLoanClient::new(&env, &contract_id);
    client.init(&admin);

    token.mint(&user, &2000i128);
    client.deposit(&user, &token_id, &1000i128);
    assert_eq!(client.get_balance(&token_id), 1000i128);

    client.deposit(&user, &token_id, &500i128);
    assert_eq!(client.get_balance(&token_id), 1500i128);
}

#[test]
fn test_withdraw() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);

    let (token_id, token) = setup_token(&env, &admin);

    let contract_id = env.register(FlashLoan, ());
    let client = FlashLoanClient::new(&env, &contract_id);
    client.init(&admin);

    token.mint(&user, &2000i128);
    client.deposit(&user, &token_id, &1000i128);
    assert_eq!(client.get_balance(&token_id), 1000i128);

    // Admin withdraws
    client.withdraw(&admin, &token_id, &400i128);
    assert_eq!(client.get_balance(&token_id), 600i128);
}

#[test]
#[should_panic(expected = "insufficient liquidity")]
fn test_flash_loan_insufficient_liquidity() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let (token_id, _) = setup_token(&env, &admin);

    let contract_id = env.register(FlashLoan, ());
    let client = FlashLoanClient::new(&env, &contract_id);
    client.init(&admin);

    // No deposits — should panic
    client.flash_loan(&token_id, &1000i128, &admin);
}

#[test]
fn test_flash_loan_success() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);

    let (token_id, token) = setup_token(&env, &admin);

    let contract_id = env.register(FlashLoan, ());
    let client = FlashLoanClient::new(&env, &contract_id);
    client.init(&admin);

    let borrower_id = env.register(MockBorrower, ());
    let borrower = MockBorrowerClient::new(&env, &borrower_id);

    // Fund pool
    token.mint(&user, &10000i128);
    client.deposit(&user, &token_id, &5000i128);
    let bal_before = client.get_balance(&token_id);
    assert_eq!(bal_before, 5000i128);

    // Give borrower enough to cover the fee
    let fee = client.get_fee(); // 30 basis points = 0.3%
    let amount: i128 = 1000;
    let fee_amount = amount * fee / 10000;
    token.mint(&borrower_id, &fee_amount);

    // Execute arbitrage (flash loan + repay)
    borrower.execute_arbitrage(&contract_id, &token_id, &amount);

    // Pool balance should have increased by fee
    assert_eq!(client.get_balance(&token_id), bal_before + fee_amount);
}

#[test]
fn test_flash_loan_verify_fails_if_not_repaid() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);

    let (token_id, token) = setup_token(&env, &admin);

    let contract_id = env.register(FlashLoan, ());
    let client = FlashLoanClient::new(&env, &contract_id);
    client.init(&admin);

    token.mint(&user, &5000i128);
    client.deposit(&user, &token_id, &5000i128);

    // BadBorrower doesn't repay
    let bad_id = env.register(BadBorrower, ());
    let bad = BadBorrowerClient::new(&env, &bad_id);

    // BadBorrower's run calls flash_loan but never repays
    // The pool balance drops by `amount`
    let bal_before = client.get_balance(&token_id);
    bad.run(&contract_id, &token_id, &1000i128);

    // Verify balance shows the pool lost tokens
    let expected = bal_before;
    assert!(!client.verify_balance(&token_id, &expected));

    // Pool now has 1000 fewer tokens
    assert_eq!(client.get_balance(&token_id), bal_before - 1000i128);
}

#[test]
fn test_flash_loan_multiple() {
    let env = Env::default();
    env.mock_all_auths();

    let admin = Address::generate(&env);
    let user = Address::generate(&env);

    let (token_id, token) = setup_token(&env, &admin);

    let contract_id = env.register(FlashLoan, ());
    let client = FlashLoanClient::new(&env, &contract_id);
    client.init(&admin);

    let borrower_id = env.register(MockBorrower, ());
    let borrower = MockBorrowerClient::new(&env, &borrower_id);

    // Fund pool
    token.mint(&user, &50000i128);
    client.deposit(&user, &token_id, &50000i128);

    let fee = client.get_fee();

    // First flash loan
    let amt1: i128 = 5000;
    let fee1 = amt1 * fee / 10000;
    token.mint(&borrower_id, &fee1);
    borrower.execute_arbitrage(&contract_id, &token_id, &amt1);

    // Second flash loan
    let amt2: i128 = 10000;
    let fee2 = amt2 * fee / 10000;
    token.mint(&borrower_id, &fee2);
    borrower.execute_arbitrage(&contract_id, &token_id, &amt2);

    let total_fee = fee1 + fee2;
    assert_eq!(client.get_balance(&token_id), 50000i128 + total_fee);
}
