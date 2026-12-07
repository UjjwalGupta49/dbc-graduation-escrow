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
        // Paying yourself is a no-op escrow; also keeps release() safe if these
        // accounts ever become typed (Anchor 1.x rejects duplicate mutable Accounts).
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

    /// Anyone can call this. The payee and the amount were fixed at creation.
    pub fn release(ctx: Context<Release>) -> Result<()> {
        let pool = dbc::read_pool_status(&ctx.accounts.dbc_pool)?;
        require!(pool.is_graduated(), EscrowError::NotGraduated);

        // The program owns the escrow account, so it can move lamports directly.
        let amount = ctx.accounts.escrow.amount;
        ctx.accounts.escrow.sub_lamports(amount)?;
        ctx.accounts.beneficiary.add_lamports(amount)?;
        emit!(Released {
            escrow: ctx.accounts.escrow.key(),
            dbc_pool: ctx.accounts.dbc_pool.key(),
            beneficiary: ctx.accounts.beneficiary.key(),
            caller: ctx.accounts.caller.key(),
            amount,
        });
        // `close = depositor` then returns the remaining rent to the depositor.
        Ok(())
    }

    /// The depositor takes everything back after the deadline, but only while
    /// the pool is still on the curve. Once the curve has filled, the
    /// beneficiary has earned the funds even if the keeper has not migrated yet.
    pub fn refund(ctx: Context<Refund>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        require!(now > ctx.accounts.escrow.deadline_ts, EscrowError::DeadlineNotReached);
        let pool = dbc::read_pool_status(&ctx.accounts.dbc_pool)?;
        require!(pool.is_on_curve(), EscrowError::AlreadyGraduated);
        emit!(Refunded {
            escrow: ctx.accounts.escrow.key(),
            dbc_pool: ctx.accounts.dbc_pool.key(),
            depositor: ctx.accounts.depositor.key(),
            amount: ctx.accounts.escrow.amount,
        });
        // `close = depositor` returns amount + rent.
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

#[event]
pub struct Released {
    pub escrow: Pubkey,
    pub dbc_pool: Pubkey,
    pub beneficiary: Pubkey,
    pub caller: Pubkey,
    pub amount: u64,
}

#[event]
pub struct Refunded {
    pub escrow: Pubkey,
    pub dbc_pool: Pubkey,
    pub depositor: Pubkey,
    pub amount: u64,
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

#[derive(Accounts)]
pub struct Release<'info> {
    pub caller: Signer<'info>,
    #[account(
        mut,
        seeds = [b"escrow", depositor.key().as_ref(), dbc_pool.key().as_ref()],
        bump = escrow.bump,
        has_one = beneficiary,
        has_one = depositor,
        has_one = dbc_pool,
        close = depositor
    )]
    pub escrow: Account<'info, Escrow>,
    /// CHECK: must match escrow.beneficiary (has_one).
    #[account(mut)]
    pub beneficiary: UncheckedAccount<'info>,
    /// CHECK: must match escrow.depositor (has_one); receives the rent.
    #[account(mut)]
    pub depositor: UncheckedAccount<'info>,
    /// CHECK: must match escrow.dbc_pool (has_one); re-read by dbc::read_pool_status.
    pub dbc_pool: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct Refund<'info> {
    #[account(mut)]
    pub depositor: Signer<'info>,
    #[account(
        mut,
        seeds = [b"escrow", depositor.key().as_ref(), dbc_pool.key().as_ref()],
        bump = escrow.bump,
        has_one = depositor,
        has_one = dbc_pool,
        close = depositor
    )]
    pub escrow: Account<'info, Escrow>,
    /// CHECK: must match escrow.dbc_pool (has_one); re-read by dbc::read_pool_status.
    pub dbc_pool: UncheckedAccount<'info>,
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
    #[msg("Pool has not graduated yet")]
    NotGraduated,
    #[msg("Deadline has not passed yet")]
    DeadlineNotReached,
    #[msg("Pool has completed its curve; the beneficiary gets the funds")]
    AlreadyGraduated,
}
