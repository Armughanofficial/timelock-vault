use anchor_lang::prelude::*;

declare_id!("DcZsXZYDYFX2GGDwZoh12jd7TX9cnXnXhqJC3EpRL893");

// ============================================================
// TIERS CONFIGURATION
// ============================================================

#[derive(AnchorSerialize, AnchorDeserialize, Clone, PartialEq, Eq)]
pub enum Tier {
    Soft,    // No lock, 0% penalty, 0% APY
    Medium,  // 6 months, 3% penalty, 2% APY
    Hard,    // 12 months, no cancel, 5% APY
}

impl Tier {
    pub fn lock_duration(&self) -> i64 {
        match self {
            Tier::Soft => 0,
            Tier::Medium => 6 * 30 * 24 * 60 * 60,
            Tier::Hard => 12 * 30 * 24 * 60 * 60,
        }
    }

    pub fn penalty_rate(&self) -> u8 {
        match self {
            Tier::Soft => 0,
            Tier::Medium => 3,
            Tier::Hard => 0,
        }
    }

    pub fn apy(&self) -> u8 {
        match self {
            Tier::Soft => 0,
            Tier::Medium => 2,
            Tier::Hard => 5,
        }
    }

    pub fn can_cancel(&self) -> bool {
        match self {
            Tier::Soft => true,
            Tier::Medium => true,
            Tier::Hard => false,
        }
    }
}

// ============================================================
// PROGRAM
// ============================================================

#[program]
pub mod timelock_vault {
    use super::*;

    // ============================================================
    // 1. DEPOSIT
    // ============================================================
    pub fn deposit(
        ctx: Context<Deposit>,
        amount: u64,
        tier: Tier,
    ) -> Result<()> {
        let vault = &mut ctx.accounts.vault;
        let user = &ctx.accounts.user;
        let clock = Clock::get()?;

        require!(amount > 0, VaultError::InvalidAmount);

        let unlock_timestamp = clock.unix_timestamp + tier.lock_duration();

        vault.owner = user.key();
        vault.co_signer = ctx.accounts.co_signer.key();
        vault.amount = amount;
        vault.unlock_timestamp = unlock_timestamp;
        vault.tier = tier.clone();
        vault.penalty_rate = tier.penalty_rate();
        vault.bump = ctx.bumps.vault;
        vault.is_released = false;
        vault.is_paused = false;

        let transfer_amount = amount;
        **vault.to_account_info().try_borrow_mut_lamports()? += transfer_amount;
        **user.to_account_info().try_borrow_mut_lamports()? -= transfer_amount;

        emit!(DepositEvent {
            owner: user.key(),
            amount,
            tier,
            unlock_timestamp,
            vault: vault.key(),
        });

        Ok(())
    }

    // ============================================================
    // 2. RELEASE BY TIME
    // ============================================================
    pub fn release_by_time(ctx: Context<ReleaseByTime>) -> Result<()> {
        let vault = &mut ctx.accounts.vault;
        let clock = Clock::get()?;

        require!(!vault.is_released, VaultError::AlreadyReleased);
        require!(!vault.is_paused, VaultError::VaultPaused);
        require!(
            clock.unix_timestamp >= vault.unlock_timestamp,
            VaultError::Locked
        );

        let amount = vault.amount;
        **vault.to_account_info().try_borrow_mut_lamports()? -= amount;
        **ctx.accounts.owner.to_account_info().try_borrow_mut_lamports()? += amount;

        vault.is_released = true;

        emit!(ReleaseEvent {
            owner: vault.owner,
            amount,
            release_type: ReleaseType::Time,
            vault: vault.key(),
        });

        Ok(())
    }

    // ============================================================
    // 3. RELEASE BY CO-SIGNER
    // ============================================================
    pub fn release_by_cosigner(ctx: Context<ReleaseByCosigner>) -> Result<()> {
        let vault = &mut ctx.accounts.vault;

        require!(!vault.is_released, VaultError::AlreadyReleased);
        require!(!vault.is_paused, VaultError::VaultPaused);

        require!(
            ctx.accounts.co_signer.key() == vault.co_signer,
            VaultError::UnauthorizedCoSigner
        );

        let amount = vault.amount;
        **vault.to_account_info().try_borrow_mut_lamports()? -= amount;
        **ctx.accounts.owner.to_account_info().try_borrow_mut_lamports()? += amount;

        vault.is_released = true;

        emit!(ReleaseEvent {
            owner: vault.owner,
            amount,
            release_type: ReleaseType::CoSigner,
            vault: vault.key(),
        });

        Ok(())
    }

    // ============================================================
    // 4. CANCEL (with Dynamic Penalty + Treasury)
    // ============================================================
    pub fn cancel(ctx: Context<Cancel>) -> Result<()> {
        let vault = &mut ctx.accounts.vault;
        let clock = Clock::get()?;

        require!(!vault.is_released, VaultError::AlreadyReleased);
        require!(!vault.is_paused, VaultError::VaultPaused);

        require!(
            ctx.accounts.owner.key() == vault.owner,
            VaultError::UnauthorizedOwner
        );

        require!(vault.tier.can_cancel(), VaultError::CannotCancel);

        require!(
            clock.unix_timestamp < vault.unlock_timestamp,
            VaultError::LockExpired
        );

        let time_remaining = vault.unlock_timestamp - clock.unix_timestamp;
        let total_lock_duration = vault.tier.lock_duration();
        let penalty_percentage = if total_lock_duration == 0 {
            0
        } else {
            let remaining_ratio = time_remaining as f64 / total_lock_duration as f64;
            if remaining_ratio > 0.75 {
                2
            } else if remaining_ratio > 0.25 {
                5
            } else {
                10
            }
        };

        let penalty = vault.amount * penalty_percentage / 100;
        let return_amount = vault.amount - penalty;

        **vault.to_account_info().try_borrow_mut_lamports()? -= vault.amount;
        **ctx.accounts.treasury.to_account_info().try_borrow_mut_lamports()? += penalty;
        **ctx.accounts.owner.to_account_info().try_borrow_mut_lamports()? += return_amount;

        vault.is_released = true;

        emit!(CancelEvent {
            owner: vault.owner,
            amount: vault.amount,
            penalty,
            return_amount,
            vault: vault.key(),
        });

        Ok(())
    }

    // ============================================================
    // 5. PAUSE / UNPAUSE
    // ============================================================
    pub fn pause_vault(ctx: Context<PauseVault>) -> Result<()> {
        let vault = &mut ctx.accounts.vault;

        require!(
            ctx.accounts.co_signer.key() == vault.co_signer,
            VaultError::UnauthorizedCoSigner
        );

        vault.is_paused = true;

        Ok(())
    }

    pub fn unpause_vault(ctx: Context<PauseVault>) -> Result<()> {
        let vault = &mut ctx.accounts.vault;

        require!(
            ctx.accounts.co_signer.key() == vault.co_signer,
            VaultError::UnauthorizedCoSigner
        );

        vault.is_paused = false;

        Ok(())
    }

    // ============================================================
    // 6. NFT RECEIPT
    // ============================================================
    pub fn mint_receipt(
        ctx: Context<MintReceipt>,
        vault_pda: Pubkey,
    ) -> Result<()> {
        let receipt = &mut ctx.accounts.receipt;
        receipt.vault = vault_pda;
        receipt.owner = ctx.accounts.user.key();
        receipt.minted_at = Clock::get()?.unix_timestamp;

        Ok(())
    }
}

// ============================================================
// ACCOUNT STRUCTS
// ============================================================

#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(
        init,
        payer = user,
        space = 8 + VaultAccount::LEN,
        seeds = [b"vault", user.key().as_ref()],
        bump
    )]
    pub vault: Account<'info, VaultAccount>,
    #[account(mut)]
    pub user: Signer<'info>,
    /// CHECK: Co-signer is a multi-sig wallet
    pub co_signer: AccountInfo<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct ReleaseByTime<'info> {
    #[account(
        mut,
        seeds = [b"vault", vault.owner.as_ref()],
        bump = vault.bump
    )]
    pub vault: Account<'info, VaultAccount>,
    /// CHECK: Owner receives the funds
    #[account(mut)]
    pub owner: AccountInfo<'info>,
}

#[derive(Accounts)]
pub struct ReleaseByCosigner<'info> {
    #[account(
        mut,
        seeds = [b"vault", vault.owner.as_ref()],
        bump = vault.bump
    )]
    pub vault: Account<'info, VaultAccount>,
    /// CHECK: Owner receives the funds
    #[account(mut)]
    pub owner: AccountInfo<'info>,
    pub co_signer: Signer<'info>,
}

#[derive(Accounts)]
pub struct Cancel<'info> {
    #[account(
        mut,
        seeds = [b"vault", vault.owner.as_ref()],
        bump = vault.bump
    )]
    pub vault: Account<'info, VaultAccount>,
    #[account(mut)]
    pub owner: Signer<'info>,
    /// CHECK: Treasury receives penalty fees
    #[account(mut)]
    pub treasury: AccountInfo<'info>,
}

#[derive(Accounts)]
pub struct PauseVault<'info> {
    #[account(
        mut,
        seeds = [b"vault", vault.owner.as_ref()],
        bump = vault.bump
    )]
    pub vault: Account<'info, VaultAccount>,
    pub co_signer: Signer<'info>,
}

#[derive(Accounts)]
pub struct MintReceipt<'info> {
    #[account(
        init,
        payer = user,
        space = 8 + ReceiptAccount::LEN,
        seeds = [b"receipt", user.key().as_ref(), vault_pda.key().as_ref()],
        bump
    )]
    pub receipt: Account<'info, ReceiptAccount>,
    /// CHECK: The vault PDA
    pub vault_pda: AccountInfo<'info>,
    #[account(mut)]
    pub user: Signer<'info>,
    pub system_program: Program<'info, System>,
}

// ============================================================
// STATE
// ============================================================

#[account]
pub struct VaultAccount {
    pub owner: Pubkey,
    pub co_signer: Pubkey,
    pub amount: u64,
    pub unlock_timestamp: i64,
    pub tier: Tier,
    pub penalty_rate: u8,
    pub bump: u8,
    pub is_released: bool,
    pub is_paused: bool,
}

impl VaultAccount {
    pub const LEN: usize = 32 + 32 + 8 + 8 + 1 + 1 + 1 + 1 + 1;
}

#[account]
pub struct ReceiptAccount {
    pub vault: Pubkey,
    pub owner: Pubkey,
    pub minted_at: i64,
}

impl ReceiptAccount {
    pub const LEN: usize = 32 + 32 + 8;
}

// ============================================================
// EVENTS
// ============================================================

#[event]
pub struct DepositEvent {
    pub owner: Pubkey,
    pub amount: u64,
    pub tier: Tier,
    pub unlock_timestamp: i64,
    pub vault: Pubkey,
}

#[event]
pub struct ReleaseEvent {
    pub owner: Pubkey,
    pub amount: u64,
    pub release_type: ReleaseType,
    pub vault: Pubkey,
}

#[event]
pub struct CancelEvent {
    pub owner: Pubkey,
    pub amount: u64,
    pub penalty: u64,
    pub return_amount: u64,
    pub vault: Pubkey,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, PartialEq, Eq)]
pub enum ReleaseType {
    Time,
    CoSigner,
}

// ============================================================
// ERRORS
// ============================================================

#[error_code]
pub enum VaultError {
    #[msg("The vault has already been released")]
    AlreadyReleased,
    #[msg("The vault is still locked")]
    Locked,
    #[msg("The lock period has expired")]
    LockExpired,
    #[msg("Only the owner can perform this action")]
    UnauthorizedOwner,
    #[msg("Only the authorized co-signer can perform this action")]
    UnauthorizedCoSigner,
    #[msg("This tier does not allow cancellation")]
    CannotCancel,
    #[msg("Invalid deposit amount")]
    InvalidAmount,
    #[msg("The vault is currently paused")]
    VaultPaused,
}