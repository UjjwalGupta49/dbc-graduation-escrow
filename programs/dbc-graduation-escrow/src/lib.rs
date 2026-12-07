use anchor_lang::{prelude::*, system_program};

pub mod dbc;

declare_id!("AdSBMECsHcocXpGbT4681Ma4MQwPTuEJY7ovLhEt1cu3");

#[program]
pub mod dbc_graduation_escrow {
    use super::*;

    pub fn create_escrow(ctx: Context<CreateEscrow>, amount: u64, deadline_ts: i64) -> Result<()> {
        require!(amount > 0, EscrowError::ZeroAmount);
        require!(deadline_ts > Clock::get()?.unix_timestamp, EscrowError::DeadlineInPast);
        let depositor = ctx.accounts.depositor.key();
        let beneficiary = ctx.accounts.beneficiary.key();
        // Anchor 1.x rejects the same mutable account twice, so release() could never run.
        require_keys_neq!(beneficiary, depositor, EscrowError::BeneficiaryIsDepositor);
        let pool = dbc::read_pool_status(&ctx.accounts.dbc_pool)?;
        require!(pool.is_on_curve(), EscrowError::PoolNotOnCurve);

        let transfer = system_program::Transfer {
            from: ctx.accounts.depositor.to_account_info(),
            to: ctx.accounts.escrow.to_account_info(),
        };
        system_program::transfer(CpiContext::new(System::id(), transfer), amount)?;

        ctx.accounts.escrow.set_inner(Escrow {
            depositor,
            beneficiary,
            dbc_pool: ctx.accounts.dbc_pool.key(),
            amount,
            deadline_ts,
            bump: ctx.bumps.escrow,
        });
        Ok(())
    }
}

#[account]
#[derive(InitSpace)]
pub struct Escrow {
    pub depositor: Pubkey,
    pub beneficiary: Pubkey,
    pub dbc_pool: Pubkey,
    pub amount: u64,
    pub deadline_ts: i64,
    pub bump: u8,
}

#[derive(Accounts)]
pub struct CreateEscrow<'info> {
    #[account(mut)]
    pub depositor: Signer<'info>,
    /// CHECK: only stored; release() pays this key.
    pub beneficiary: UncheckedAccount<'info>,
    /// CHECK: owner, length and discriminator are checked by dbc::read_pool_status.
    pub dbc_pool: UncheckedAccount<'info>,
    #[account(
        init,
        payer = depositor,
        space = 8 + Escrow::INIT_SPACE,
        seeds = [b"escrow", depositor.key().as_ref(), dbc_pool.key().as_ref()],
        bump
    )]
    pub escrow: Account<'info, Escrow>,
    pub system_program: Program<'info, System>,
}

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
    #[msg("Amount must be greater than zero")]
    ZeroAmount,
    #[msg("Deadline must be in the future")]
    DeadlineInPast,
    #[msg("Beneficiary must differ from the depositor")]
    BeneficiaryIsDepositor,
    #[msg("Pool is no longer on the bonding curve")]
    PoolNotOnCurve,
}
