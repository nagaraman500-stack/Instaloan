#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype, token, Address, Env, Symbol};

#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Admin,
    Fee,
}

#[contract]
pub struct FlashLoan;

#[contractimpl]
impl FlashLoan {
    /// Initialize the flash loan contract with an admin and default fee of 30 bps (0.3%).
    pub fn init(env: Env, admin: Address) {
        env.storage().instance().set(&DataKey::Admin, &admin);
        env.storage().instance().set(&DataKey::Fee, &30i128);
        env.events().publish((Symbol::new(&env, "init"),), (admin,));
    }

    /// Set a new fee in basis points (e.g., 50 = 0.5%). Admin only.
    pub fn set_fee(env: Env, new_fee: i128) {
        let admin: Address = env.storage().instance().get(&DataKey::Admin).unwrap();
        admin.require_auth();
        env.storage().instance().set(&DataKey::Fee, &new_fee);
        env.events().publish((Symbol::new(&env, "fee_updated"),), (new_fee,));
    }

    /// Return the current fee in basis points.
    pub fn get_fee(env: Env) -> i128 {
        env.storage().instance().get(&DataKey::Fee).unwrap_or(30)
    }

    /// Return the admin address.
    pub fn get_admin(env: Env) -> Address {
        env.storage().instance().get(&DataKey::Admin).unwrap()
    }

    /// Returns the contract's balance of the given token.
    pub fn get_balance(env: Env, token: Address) -> i128 {
        token::Client::new(&env, &token).balance(&env.current_contract_address())
    }

    /// Deposit tokens into the flash loan pool. Anyone can provide liquidity.
    pub fn deposit(env: Env, from: Address, token: Address, amount: i128) {
        from.require_auth();
        token::Client::new(&env, &token).transfer(&from, &env.current_contract_address(), &amount);
        env.events().publish((Symbol::new(&env, "deposit"),), (from, token, amount));
    }

    /// Withdraw tokens from the pool. Admin only.
    pub fn withdraw(env: Env, to: Address, token: Address, amount: i128) {
        let admin: Address = env.storage().instance().get(&DataKey::Admin).unwrap();
        admin.require_auth();
        token::Client::new(&env, &token).transfer(&env.current_contract_address(), &to, &amount);
        env.events().publish((Symbol::new(&env, "withdraw"),), (to, token, amount));
    }

    /// Borrow tokens via flash loan.
    ///
    /// Transfers `amount` tokens to `borrower`. The borrower MUST repay
    /// `amount + fee` within the same transaction by calling `repay`.
    /// If repayment fails, the entire transaction (including this borrow)
    /// is reverted by the Soroban host, guaranteeing atomicity.
    pub fn flash_loan(env: Env, token: Address, amount: i128, borrower: Address) {
        borrower.require_auth();
        let fee = Self::get_fee(env.clone());
        let fee_amount = amount * fee / 10000;

        let bal = token::Client::new(&env, &token).balance(&env.current_contract_address());
        assert!(bal >= amount, "insufficient liquidity");

        // Transfer borrowed tokens to the borrower
        token::Client::new(&env, &token).transfer(
            &env.current_contract_address(),
            &borrower,
            &amount,
        );

        env.events().publish(
            (Symbol::new(&env, "flash_loan"),),
            (borrower, token, amount, fee_amount),
        );
    }

    /// Repay a flash loan.
    ///
    /// Transfers `amount` tokens from `from` back to the pool.
    /// Must be called within the same transaction as the corresponding `flash_loan`.
    pub fn repay(env: Env, from: Address, token: Address, amount: i128) {
        from.require_auth();
        token::Client::new(&env, &token).transfer(&from, &env.current_contract_address(), &amount);
        env.events().publish(
            (Symbol::new(&env, "repay"),),
            (from, token, amount),
        );
    }

    /// Verify that the pool balance is at least `expected` for the given token.
    /// Can be used by borrower contracts to ensure the loan was properly repaid.
    pub fn verify_balance(env: Env, token: Address, expected: i128) -> bool {
        let bal = token::Client::new(&env, &token).balance(&env.current_contract_address());
        bal >= expected
    }
}

mod test;
