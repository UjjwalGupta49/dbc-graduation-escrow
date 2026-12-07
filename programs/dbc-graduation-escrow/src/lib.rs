use anchor_lang::prelude::*;

pub mod dbc;

declare_id!("AdSBMECsHcocXpGbT4681Ma4MQwPTuEJY7ovLhEt1cu3");

#[program]
pub mod dbc_graduation_escrow {}

#[error_code]
pub enum EscrowError {
    #[msg("Pool account is not owned by the DBC program")]
    WrongPoolOwner,
    #[msg("Pool account is not 424 bytes long")]
    WrongPoolSize,
    #[msg("Account is not a DBC VirtualPool")]
    WrongPoolDiscriminator,
    #[msg("TransferHookPool is not supported")]
    UnsupportedPoolType,
}
