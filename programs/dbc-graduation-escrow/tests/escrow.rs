//! LiteSVM tests for create_escrow, release and refund.
//! No Meteora binary is loaded: the program only reads the pool account,
//! so a 424-byte account owned by the DBC program id is enough.

use {
    anchor_lang::{
        prelude::{Clock, Pubkey},
        solana_program::{instruction::Instruction, system_program},
        AccountDeserialize, AnchorDeserialize, Discriminator, InstructionData, ToAccountMetas,
    },
    base64::{engine::general_purpose::STANDARD, Engine},
    dbc_graduation_escrow::{dbc, Escrow, EscrowError, Refunded, Released},
    litesvm::{types::TransactionResult, LiteSVM},
    solana_account::Account,
    solana_keypair::Keypair,
    solana_message::{Message, VersionedMessage},
    solana_signer::Signer,
    solana_transaction::{versioned::VersionedTransaction, InstructionError, TransactionError},
};

const SOL: u64 = 1_000_000_000;
const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;
const AMOUNT: u64 = 2 * SOL;

struct Ctx {
    svm: LiteSVM,
    depositor: Keypair,
    beneficiary: Keypair,
    pool: Pubkey,
}

impl Ctx {
    fn escrow(&self) -> Pubkey {
        escrow_pda(&self.depositor.pubkey(), &self.pool)
    }
    fn balance(&self, key: &Pubkey) -> u64 {
        self.svm.get_account(key).map(|a| a.lamports).unwrap_or(0)
    }
}

fn escrow_pda(depositor: &Pubkey, pool: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[b"escrow", depositor.as_ref(), pool.as_ref()],
        &dbc_graduation_escrow::id(),
    )
    .0
}

/// A synthetic DBC pool: 424 bytes by default, chosen discriminator and flags.
fn pool_bytes(disc: [u8; 8], len: usize, is_migrated: u8, progress: u8) -> Vec<u8> {
    let mut data = vec![0u8; len];
    data[..8].copy_from_slice(&disc);
    if len > dbc::MIGRATION_PROGRESS_OFFSET {
        data[dbc::IS_MIGRATED_OFFSET] = is_migrated;
        data[dbc::MIGRATION_PROGRESS_OFFSET] = progress;
    }
    data
}

fn set_pool(svm: &mut LiteSVM, key: Pubkey, owner: Pubkey, data: Vec<u8>) {
    let account = Account { lamports: 10 * SOL, data, owner, executable: false, rent_epoch: 0 };
    svm.set_account(key, account).unwrap();
}

fn set_flags(svm: &mut LiteSVM, key: Pubkey, is_migrated: u8, progress: u8) {
    let mut account = svm.get_account(&key).unwrap();
    account.data[dbc::IS_MIGRATED_OFFSET] = is_migrated;
    account.data[dbc::MIGRATION_PROGRESS_OFFSET] = progress;
    svm.set_account(key, account).unwrap();
}

fn warp_to(svm: &mut LiteSVM, unix_timestamp: i64) {
    let mut clock = svm.get_sysvar::<Clock>();
    clock.unix_timestamp = unix_timestamp;
    svm.set_sysvar::<Clock>(&clock);
}

fn send(svm: &mut LiteSVM, ix: Instruction, signer: &Keypair) -> TransactionResult {
    let blockhash = svm.latest_blockhash();
    let msg = Message::new_with_blockhash(&[ix], Some(&signer.pubkey()), &blockhash);
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(msg), &[signer]).unwrap();
    let res = svm.send_transaction(tx);
    svm.expire_blockhash();
    res
}

fn assert_err(res: TransactionResult, expected: EscrowError) {
    let code = u32::from(expected);
    let err = res.expect_err("transaction should fail");
    assert_eq!(
        err.err,
        TransactionError::InstructionError(0, InstructionError::Custom(code)),
        "expected {expected:?} ({code}); logs: {:#?}",
        err.meta.logs
    );
}

/// Program loaded, clock at NOW, funded depositor, live (on-curve) pool.
fn setup() -> Ctx {
    let mut svm = LiteSVM::new();
    let bytes = include_bytes!(concat!(env!("CARGO_TARGET_TMPDIR"), "/../deploy/dbc_graduation_escrow.so"));
    svm.add_program(dbc_graduation_escrow::id(), bytes).unwrap();
    warp_to(&mut svm, NOW);
    let depositor = Keypair::new();
    let beneficiary = Keypair::new();
    svm.airdrop(&depositor.pubkey(), 10 * SOL).unwrap();
    let pool = Pubkey::new_unique();
    set_pool(&mut svm, pool, dbc::PROGRAM_ID, pool_bytes(dbc::VIRTUAL_POOL_DISCRIMINATOR, dbc::POOL_ACCOUNT_LEN, 0, 0));
    Ctx { svm, depositor, beneficiary, pool }
}

fn create_ix(depositor: &Pubkey, beneficiary: &Pubkey, pool: &Pubkey, amount: u64, deadline_ts: i64) -> Instruction {
    Instruction::new_with_bytes(
        dbc_graduation_escrow::id(),
        &dbc_graduation_escrow::instruction::CreateEscrow { amount, deadline_ts }.data(),
        dbc_graduation_escrow::accounts::CreateEscrow {
            depositor: *depositor,
            beneficiary: *beneficiary,
            dbc_pool: *pool,
            escrow: escrow_pda(depositor, pool),
            system_program: system_program::ID,
        }
        .to_account_metas(None),
    )
}

fn create(c: &mut Ctx) -> TransactionResult {
    let ix = create_ix(&c.depositor.pubkey(), &c.beneficiary.pubkey(), &c.pool, AMOUNT, NOW + DAY);
    send(&mut c.svm, ix, &c.depositor)
}

#[test]
fn create_on_live_pool_moves_lamports_and_saves_state() {
    let mut c = setup();
    let before = c.balance(&c.depositor.pubkey());
    create(&mut c).unwrap();

    let account = c.svm.get_account(&c.escrow()).unwrap();
    let rent = c.svm.minimum_balance_for_rent_exemption(account.data.len());
    assert_eq!(account.lamports, AMOUNT + rent);
    assert_eq!(before - c.balance(&c.depositor.pubkey()), AMOUNT + rent + 5000);

    let escrow = Escrow::try_deserialize(&mut account.data.as_slice()).unwrap();
    assert_eq!(escrow.depositor, c.depositor.pubkey());
    assert_eq!(escrow.beneficiary, c.beneficiary.pubkey());
    assert_eq!(escrow.dbc_pool, c.pool);
    assert_eq!(escrow.amount, AMOUNT);
    assert_eq!(escrow.deadline_ts, NOW + DAY);
}

#[test]
fn create_rejects_zero_amount() {
    let mut c = setup();
    let ix = create_ix(&c.depositor.pubkey(), &c.beneficiary.pubkey(), &c.pool, 0, NOW + DAY);
    assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::ZeroAmount);
}

#[test]
fn create_rejects_deadline_in_past() {
    let mut c = setup();
    let ix = create_ix(&c.depositor.pubkey(), &c.beneficiary.pubkey(), &c.pool, AMOUNT, NOW);
    assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::DeadlineInPast);
}

#[test]
fn create_rejects_beneficiary_equal_to_depositor() {
    let mut c = setup();
    let ix = create_ix(&c.depositor.pubkey(), &c.depositor.pubkey(), &c.pool, AMOUNT, NOW + DAY);
    assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::BeneficiaryIsDepositor);
}

#[test]
fn create_rejects_migrated_and_curve_complete_pools() {
    for (is_migrated, progress) in [(1, 3), (0, 1)] {
        let mut c = setup();
        set_flags(&mut c.svm, c.pool, is_migrated, progress);
        assert_err(create(&mut c), EscrowError::PoolNotOnCurve);
    }
}

fn release_ix(c: &Ctx, caller: &Pubkey) -> Instruction {
    Instruction::new_with_bytes(
        dbc_graduation_escrow::id(),
        &dbc_graduation_escrow::instruction::Release {}.data(),
        dbc_graduation_escrow::accounts::Release {
            caller: *caller,
            escrow: c.escrow(),
            beneficiary: c.beneficiary.pubkey(),
            depositor: c.depositor.pubkey(),
            dbc_pool: c.pool,
        }
        .to_account_metas(None),
    )
}

#[test]
fn release_on_live_pool_fails_not_graduated() {
    let mut c = setup();
    create(&mut c).unwrap();
    let ix = release_ix(&c, &c.depositor.pubkey());
    assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::NotGraduated);
}

#[test]
fn release_fails_while_migration_is_in_progress() {
    for progress in [1, 2] {
        let mut c = setup();
        create(&mut c).unwrap();
        set_flags(&mut c.svm, c.pool, 0, progress);
        let ix = release_ix(&c, &c.depositor.pubkey());
        assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::NotGraduated);
    }
}

/// Graduate the pool, release, and check the exact lamport moves.
fn release_after_graduation(c: &mut Ctx, caller: &Keypair) {
    create(c).unwrap();
    set_flags(&mut c.svm, c.pool, 1, dbc::CREATED_POOL);
    let escrow = c.escrow();
    let escrow_lamports = c.balance(&escrow);
    let rent = escrow_lamports - AMOUNT;
    let (depositor, beneficiary) = (c.depositor.pubkey(), c.beneficiary.pubkey());
    let (dep_before, ben_before) = (c.balance(&depositor), c.balance(&beneficiary));
    let fee = |k: &Pubkey| if *k == caller.pubkey() { 5000 } else { 0 };

    let ix = release_ix(c, &caller.pubkey());
    send(&mut c.svm, ix, caller).unwrap();

    assert_eq!(c.balance(&beneficiary) + fee(&beneficiary), ben_before + AMOUNT);
    assert_eq!(c.balance(&depositor) + fee(&depositor), dep_before + rent);
    assert!(c.svm.get_account(&escrow).map_or(true, |a| a.lamports == 0 && a.data.is_empty()));
}

#[test]
fn anyone_can_release_after_graduation() {
    let mut c = setup();
    let keeper = Keypair::new();
    c.svm.airdrop(&keeper.pubkey(), SOL).unwrap();
    release_after_graduation(&mut c, &keeper);
    assert_eq!(c.balance(&keeper.pubkey()), SOL - 5000);
}

#[test]
fn beneficiary_can_release_itself() {
    let mut c = setup();
    c.svm.airdrop(&c.beneficiary.pubkey(), SOL).unwrap();
    let caller = c.beneficiary.insecure_clone();
    release_after_graduation(&mut c, &caller);
}

#[test]
fn depositor_can_release_itself() {
    let mut c = setup();
    let caller = c.depositor.insecure_clone();
    release_after_graduation(&mut c, &caller);
}

fn refund_ix(c: &Ctx) -> Instruction {
    Instruction::new_with_bytes(
        dbc_graduation_escrow::id(),
        &dbc_graduation_escrow::instruction::Refund {}.data(),
        dbc_graduation_escrow::accounts::Refund {
            depositor: c.depositor.pubkey(),
            escrow: c.escrow(),
            dbc_pool: c.pool,
        }
        .to_account_metas(None),
    )
}

#[test]
fn refund_before_deadline_fails() {
    let mut c = setup();
    create(&mut c).unwrap();
    warp_to(&mut c.svm, NOW + DAY); // equal to the deadline is still too early
    let ix = refund_ix(&c);
    assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::DeadlineNotReached);
}

#[test]
fn refund_after_deadline_on_live_pool_returns_everything() {
    let mut c = setup();
    create(&mut c).unwrap();
    let escrow = c.escrow();
    let escrow_lamports = c.balance(&escrow);
    let before = c.balance(&c.depositor.pubkey());
    warp_to(&mut c.svm, NOW + DAY + 1);

    let ix = refund_ix(&c);
    send(&mut c.svm, ix, &c.depositor).unwrap();

    assert_eq!(c.balance(&c.depositor.pubkey()), before + escrow_lamports - 5000);
    assert!(escrow_lamports > AMOUNT); // amount + rent came back
    assert!(c.svm.get_account(&escrow).map_or(true, |a| a.lamports == 0 && a.data.is_empty()));
}

#[test]
fn refund_after_deadline_is_blocked_once_the_curve_is_complete() {
    // (1, 3) migrated; (0, 1) curve filled, waiting for the keeper; (0, 2) locked vesting.
    for (is_migrated, progress) in [(1, 3), (0, 1), (0, 2)] {
        let mut c = setup();
        create(&mut c).unwrap();
        set_flags(&mut c.svm, c.pool, is_migrated, progress);
        warp_to(&mut c.svm, NOW + DAY + 1);
        let ix = refund_ix(&c);
        assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::AlreadyGraduated);
    }
}

#[test]
fn stranger_cannot_refund() {
    let mut c = setup();
    create(&mut c).unwrap();
    warp_to(&mut c.svm, NOW + DAY + 1);
    let stranger = Keypair::new();
    c.svm.airdrop(&stranger.pubkey(), SOL).unwrap();
    let mut ix = refund_ix(&c);
    ix.accounts[0].pubkey = stranger.pubkey();
    let err = send(&mut c.svm, ix, &stranger).unwrap_err();
    // Seeds are derived from the signer, so the PDA check fails first (2006).
    assert_eq!(err.err, TransactionError::InstructionError(0, InstructionError::Custom(2006)));
}

/// Find the one `Program data:` log line for event `E` and decode it.
fn event<E: AnchorDeserialize + Discriminator>(logs: &[String]) -> E {
    let found: Vec<E> = logs
        .iter()
        .filter_map(|l| l.strip_prefix("Program data: "))
        .map(|b64| STANDARD.decode(b64).unwrap())
        .filter(|d| d.starts_with(E::DISCRIMINATOR))
        .map(|d| E::try_from_slice(&d[E::DISCRIMINATOR.len()..]).unwrap())
        .collect();
    assert_eq!(found.len(), 1);
    found.into_iter().next().unwrap()
}

#[test]
fn release_emits_released_event() {
    let mut c = setup();
    create(&mut c).unwrap();
    set_flags(&mut c.svm, c.pool, 1, dbc::CREATED_POOL);
    let ix = release_ix(&c, &c.depositor.pubkey());
    let meta = send(&mut c.svm, ix, &c.depositor).unwrap();
    let e: Released = event(&meta.logs);
    assert_eq!(e.escrow, c.escrow());
    assert_eq!(e.dbc_pool, c.pool);
    assert_eq!(e.beneficiary, c.beneficiary.pubkey());
    assert_eq!(e.caller, c.depositor.pubkey());
    assert_eq!(e.amount, AMOUNT);
}

#[test]
fn refund_emits_refunded_event() {
    let mut c = setup();
    create(&mut c).unwrap();
    warp_to(&mut c.svm, NOW + DAY + 1);
    let ix = refund_ix(&c);
    let meta = send(&mut c.svm, ix, &c.depositor).unwrap();
    let e: Refunded = event(&meta.logs);
    assert_eq!(e.escrow, c.escrow());
    assert_eq!(e.dbc_pool, c.pool);
    assert_eq!(e.depositor, c.depositor.pubkey());
    assert_eq!(e.amount, AMOUNT);
}

#[test]
fn fake_pool_with_identical_bytes_but_wrong_owner_is_rejected() {
    let mut c = setup();
    let bytes = c.svm.get_account(&c.pool).unwrap().data;
    set_pool(&mut c.svm, c.pool, system_program::ID, bytes.clone());
    assert_err(create(&mut c), EscrowError::WrongPoolOwner);

    // Swap in a System-owned copy with "migrated" bytes after a real create.
    let mut c = setup();
    create(&mut c).unwrap();
    let mut fake = bytes;
    fake[dbc::IS_MIGRATED_OFFSET] = 1;
    fake[dbc::MIGRATION_PROGRESS_OFFSET] = dbc::CREATED_POOL;
    set_pool(&mut c.svm, c.pool, system_program::ID, fake);
    let ix = release_ix(&c, &c.depositor.pubkey());
    assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::WrongPoolOwner);
}

#[test]
fn transfer_hook_pool_is_rejected() {
    let mut c = setup();
    let data = pool_bytes(dbc::TRANSFER_HOOK_POOL_DISCRIMINATOR, dbc::POOL_ACCOUNT_LEN, 0, 0);
    set_pool(&mut c.svm, c.pool, dbc::PROGRAM_ID, data);
    assert_err(create(&mut c), EscrowError::UnsupportedPoolType);
}

#[test]
fn unknown_discriminator_is_rejected() {
    let mut c = setup();
    let data = pool_bytes([9; 8], dbc::POOL_ACCOUNT_LEN, 0, 0);
    set_pool(&mut c.svm, c.pool, dbc::PROGRAM_ID, data);
    assert_err(create(&mut c), EscrowError::WrongPoolDiscriminator);
}

#[test]
fn wrong_length_pool_is_rejected() {
    for len in [423, 425] {
        let mut c = setup();
        let data = pool_bytes(dbc::VIRTUAL_POOL_DISCRIMINATOR, len, 0, 0);
        set_pool(&mut c.svm, c.pool, dbc::PROGRAM_ID, data);
        assert_err(create(&mut c), EscrowError::WrongPoolSize);
    }
}

fn fixture(name: &str) -> (Pubkey, Account) {
    let path = format!("{}/../../fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let a = &json["account"];
    let account = Account {
        lamports: a["lamports"].as_u64().unwrap(),
        data: STANDARD.decode(a["data"][0].as_str().unwrap()).unwrap(),
        owner: a["owner"].as_str().unwrap().parse().unwrap(),
        executable: false,
        rent_epoch: 0,
    };
    (json["pubkey"].as_str().unwrap().parse().unwrap(), account)
}

#[test]
fn create_on_real_migrated_devnet_pool_fails() {
    let mut c = setup();
    let (key, account) = fixture("migrated_pool");
    c.svm.set_account(key, account).unwrap();
    c.pool = key;
    assert_err(create(&mut c), EscrowError::PoolNotOnCurve);
}

#[test]
fn real_devnet_pools_end_to_end() {
    // Create against the real live pool, then replace its bytes with the
    // real migrated pool's bytes, as if it graduated.
    let mut c = setup();
    let (live_key, live) = fixture("live_pool");
    let (_, migrated) = fixture("migrated_pool");
    c.svm.set_account(live_key, live).unwrap();
    c.pool = live_key;
    create(&mut c).unwrap();
    let ix = release_ix(&c, &c.depositor.pubkey());
    assert_err(send(&mut c.svm, ix, &c.depositor), EscrowError::NotGraduated);

    c.svm.set_account(live_key, migrated).unwrap();
    let before = c.balance(&c.beneficiary.pubkey());
    let ix = release_ix(&c, &c.depositor.pubkey());
    send(&mut c.svm, ix, &c.depositor).unwrap();
    assert_eq!(c.balance(&c.beneficiary.pubkey()), before + AMOUNT);
}
