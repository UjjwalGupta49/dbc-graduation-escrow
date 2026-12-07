//! Just enough of Meteora's Dynamic Bonding Curve (DBC) pool layout to tell
//! whether a pool has graduated. Values come from the DBC docs and the IDL in
//! the MIT-licensed dynamic-bonding-curve-sdk. Offsets count from the start of
//! the account data, so they include the 8-byte discriminator.

use anchor_lang::prelude::*;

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
