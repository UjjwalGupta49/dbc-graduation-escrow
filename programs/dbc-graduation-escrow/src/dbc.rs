//! Just enough of Meteora's Dynamic Bonding Curve (DBC) pool layout to tell
//! whether a pool has graduated. Values come from the DBC docs and the IDL in
//! the MIT-licensed dynamic-bonding-curve-sdk. Offsets count from the start of
//! the account data, so they include the 8-byte discriminator.

use anchor_lang::prelude::*;

use crate::EscrowError;

pub const PROGRAM_ID: Pubkey = pubkey!("dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN");

pub const VIRTUAL_POOL_DISCRIMINATOR: [u8; 8] = [213, 224, 5, 209, 98, 69, 119, 92];
pub const TRANSFER_HOOK_POOL_DISCRIMINATOR: [u8; 8] = [237, 219, 184, 23, 42, 189, 169, 35];

pub const POOL_ACCOUNT_LEN: usize = 424;
pub const QUOTE_RESERVE_OFFSET: usize = 240;
pub const IS_MIGRATED_OFFSET: usize = 305;
pub const MIGRATION_PROGRESS_OFFSET: usize = 308;

/// `migration_progress` values (DBC's MigrationProgress enum, stored as a u8).
pub const PRE_BONDING_CURVE: u8 = 0;
pub const POST_BONDING_CURVE: u8 = 1;
pub const LOCKED_VESTING: u8 = 2;
pub const CREATED_POOL: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolStatus {
    pub quote_reserve: u64,
    pub is_migrated: u8,
    pub migration_progress: u8,
}

impl PoolStatus {
    /// Still trading on the curve: the curve has not filled yet.
    pub fn is_on_curve(&self) -> bool {
        self.is_migrated == 0 && self.migration_progress == PRE_BONDING_CURVE
    }

    /// Migrated to DAMM v2 and the new pool exists.
    pub fn is_graduated(&self) -> bool {
        self.is_migrated == 1 && self.migration_progress == CREATED_POOL
    }
}

/// Read a DBC pool's status from an account passed to our program.
pub fn read_pool_status(info: &AccountInfo) -> Result<PoolStatus> {
    parse_pool(info.owner, &info.try_borrow_data()?)
}

/// The checks run in this order: owner, length, discriminator.
pub fn parse_pool(owner: &Pubkey, data: &[u8]) -> Result<PoolStatus> {
    require_keys_eq!(*owner, PROGRAM_ID, EscrowError::WrongPoolOwner);
    require_eq!(data.len(), POOL_ACCOUNT_LEN, EscrowError::WrongPoolSize);
    let disc: [u8; 8] = data[..8].try_into().unwrap();
    require!(disc != TRANSFER_HOOK_POOL_DISCRIMINATOR, EscrowError::UnsupportedPoolType);
    require!(disc == VIRTUAL_POOL_DISCRIMINATOR, EscrowError::WrongPoolDiscriminator);
    let reserve = &data[QUOTE_RESERVE_OFFSET..QUOTE_RESERVE_OFFSET + 8];
    Ok(PoolStatus {
        quote_reserve: u64::from_le_bytes(reserve.try_into().unwrap()),
        is_migrated: data[IS_MIGRATED_OFFSET],
        migration_progress: data[MIGRATION_PROGRESS_OFFSET],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(disc: [u8; 8], len: usize) -> Vec<u8> {
        let mut data = vec![0u8; len];
        data[..8].copy_from_slice(&disc);
        data
    }

    fn err(e: EscrowError) -> Error {
        e.into()
    }

    #[test]
    fn reads_the_three_fields() {
        let mut data = pool(VIRTUAL_POOL_DISCRIMINATOR, POOL_ACCOUNT_LEN);
        data[QUOTE_RESERVE_OFFSET..QUOTE_RESERVE_OFFSET + 8].copy_from_slice(&123u64.to_le_bytes());
        data[IS_MIGRATED_OFFSET] = 1;
        data[MIGRATION_PROGRESS_OFFSET] = CREATED_POOL;
        let s = parse_pool(&PROGRAM_ID, &data).unwrap();
        assert_eq!(s, PoolStatus { quote_reserve: 123, is_migrated: 1, migration_progress: 3 });
        assert!(s.is_graduated() && !s.is_on_curve());
    }

    #[test]
    fn checks_owner_before_anything_else() {
        // Too short and no discriminator: the owner error must still win.
        assert_eq!(parse_pool(&Pubkey::default(), &[0u8; 3]).unwrap_err(), err(EscrowError::WrongPoolOwner));
    }

    #[test]
    fn rejects_wrong_length() {
        for len in [423, 425] {
            let data = pool(VIRTUAL_POOL_DISCRIMINATOR, len);
            assert_eq!(parse_pool(&PROGRAM_ID, &data).unwrap_err(), err(EscrowError::WrongPoolSize));
        }
    }

    #[test]
    fn rejects_transfer_hook_pool_and_unknown_discriminators() {
        let hook = pool(TRANSFER_HOOK_POOL_DISCRIMINATOR, POOL_ACCOUNT_LEN);
        assert_eq!(parse_pool(&PROGRAM_ID, &hook).unwrap_err(), err(EscrowError::UnsupportedPoolType));
        let other = pool([1; 8], POOL_ACCOUNT_LEN);
        assert_eq!(parse_pool(&PROGRAM_ID, &other).unwrap_err(), err(EscrowError::WrongPoolDiscriminator));
    }
}
