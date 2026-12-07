Built December 2026.

# dbc-graduation-escrow

An Anchor program that holds SOL until a Meteora Dynamic Bonding Curve (DBC) pool graduates.
When the pool has migrated to DAMM v2, anyone can call `release` and the SOL goes to the beneficiary.
If the pool is still on its curve after a deadline, the depositor can take the SOL back.

Who would use this:

- A launch marketing budget. A backer locks SOL for the team's marketing agency. The agency is paid only if the token actually graduates.
- An OTC deal tied to graduation. A buyer commits SOL to a seller on the condition that the pool reaches migration by a date.

The program reads the DBC pool account directly. It does not call DBC, and it includes no Meteora program code.

## How DBC graduation works

1. A token launches on a DBC pool. Buyers trade against a bonding curve, and the pool collects quote tokens (SOL here) in `quote_reserve`.
2. When `quote_reserve` reaches the config's `migration_quote_threshold`, the curve is complete. `migration_progress` moves from `0` (PreBondingCurve) to `1` (PostBondingCurve).
3. A migration keeper then moves the liquidity to a DAMM pool. Along the way `migration_progress` can pass `2` (LockedVesting). When the new pool exists it is `3` (CreatedPool), and `is_migrated` is `1`.
4. Meteora's keeper runs on mainnet only. On devnet, someone has to migrate the pool with the Manual Migrator at https://migrator.meteora.ag.

Docs: https://docs.meteora.ag/developer-guides/dbc and https://docs.meteora.ag/developer-guides/dbc/program/accounts

## Instructions

| Instruction | Who signs | What it does |
|---|---|---|
| `create_escrow(amount, deadline_ts)` | depositor | Checks the pool is a DBC `VirtualPool` still on its curve (`is_migrated == 0`, `migration_progress == 0`). Moves `amount` lamports into a new escrow PDA. |
| `release()` | anyone | Requires `is_migrated == 1` and `migration_progress == 3`. Pays `amount` to the beneficiary, closes the escrow and returns the rent to the depositor. Emits `Released`. |
| `refund()` | depositor | Requires `now > deadline_ts` and the pool still at `migration_progress == 0`. Closes the escrow and returns `amount` plus rent to the depositor. Emits `Refunded`. |

## Accounts

| Account | Used in | Why it is there |
|---|---|---|
| `depositor` | all | Pays the SOL and the rent. Signs `create_escrow` and `refund`. Gets the rent back when the escrow closes. Part of the escrow seeds. |
| `beneficiary` | create, release | Only stored at creation. `release` checks it with `has_one`, so a caller cannot send the money anywhere else. Must differ from the depositor (see Gotchas). |
| `dbc_pool` | all | The DBC pool whose state decides the outcome. It is an `UncheckedAccount` because it belongs to another program. The checks are in `dbc::read_pool_status`. Part of the escrow seeds. |
| `escrow` | all | PDA `[b"escrow", depositor, dbc_pool]`. Holds the SOL and stores `{depositor, beneficiary, dbc_pool, amount, deadline_ts, bump}`. The bump is saved at creation and reused. |
| `caller` | release | Any signer. It pays the transaction fee and nothing else. |
| `system_program` | create | Moves the lamports into the new escrow. |

`release` and `refund` move lamports out of the escrow by editing balances directly. That works because this program owns the escrow account. No System Program call is needed.

## DBC pool layout used

Offsets count from the start of the account data, so they include the 8-byte discriminator. The pool fields themselves (`pool_state`) start at byte 8. These match the constants in `programs/dbc-graduation-escrow/src/dbc.rs`.

| Field | Offset | Size | Type |
|---|---|---|---|
| discriminator | 0 | 8 | `[u8; 8]` |
| `quote_reserve` | 240 | 8 | `u64`, little endian |
| `is_migrated` | 305 | 1 | `u8` |
| `migration_progress` | 308 | 1 | `u8` |
| total account size | - | 424 | |

| Constant | Value |
|---|---|
| DBC program id (mainnet and devnet) | `dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN` |
| `VirtualPool` discriminator | `[213, 224, 5, 209, 98, 69, 119, 92]` |
| `TransferHookPool` discriminator (rejected) | `[237, 219, 184, 23, 42, 189, 169, 35]` |

`migration_progress` values: `0` PreBondingCurve, `1` PostBondingCurve, `2` LockedVesting, `3` CreatedPool. The IDL stores this field as a plain `u8`. The names come from the DBC docs.

I worked out the offsets from the field order of `PoolState` in the DBC IDL. Then I checked them against two real devnet pools. `tests/fixtures.rs` runs that check on every `cargo test`:

| Pool (devnet) | `quote_reserve` | `is_migrated` | `migration_progress` |
|---|---|---|---|
| `1U6hc9wXXh72wCMsN1Fnces4ekGnw4U3qamp5K8XDd7` | 85140000000 | 1 | 3 |
| `11iuqvcUBTL4FrqytcnJVoNgRoEh3mpDK2cLa41BV8n` | 19776406 | 0 | 0 |

## Reading another program's account safely

`dbc::read_pool_status` runs three checks in a fixed order before it reads any field.

### 1. Owner first

Anyone can create an account with exactly the same 424 bytes as a real pool, with `is_migrated = 1` set. Only the DBC program can create an account that DBC owns. So the owner is the one thing an attacker cannot copy.

The length and discriminator checks mean nothing on an account someone else controls. A fake account can have the right length and the right first 8 bytes. That is why the owner check runs first: `owner == dbcij3...`, or `WrongPoolOwner`.

The escrow also stores `dbc_pool` at creation. `release` and `refund` check it with `has_one`, so nobody can swap in a different real DBC pool that has already graduated.

### 2. Length, then discriminator

- The account must be exactly 424 bytes (`WrongPoolSize`). If DBC ever grows the account, this check fails closed. The escrow stops working instead of reading the wrong bytes.
- The first 8 bytes must be the `VirtualPool` discriminator. DBC also owns config accounts and other account types. Only the discriminator tells them apart. A `TransferHookPool` gets its own error (`UnsupportedPoolType`). Anything else gets `WrongPoolDiscriminator`.

### 3. Why anyone can call `release`

The destination and the amount are fixed when the escrow is created. The caller passes the beneficiary account, but `has_one = beneficiary` rejects any other key. So the caller cannot redirect the funds, and the caller only pays a fee. This lets a keeper bot, the beneficiary or the depositor trigger the payout as soon as the pool graduates. Nobody has to wait for the other side to sign.

### 4. Why `refund` checks the pool too

A deadline alone is not enough. Say the pool graduates one minute after the deadline. If `refund` only checked the time, the depositor could race the keeper, take the SOL back and leave the beneficiary with nothing after the condition was met.

So `refund` also requires `is_migrated == 0` and `migration_progress == 0`. Once the curve is complete (`migration_progress >= 1`), graduation only waits on the keeper. At that point the beneficiary has earned the money, so `refund` returns `AlreadyGraduated`.

The trade-off: if a pool reaches `1` and nobody ever migrates it, the SOL stays locked. Neither `release` nor `refund` will work. On mainnet the keeper migrates pools. On devnet there is no keeper, so someone has to use the Manual Migrator (https://migrator.meteora.ag).

### 5. Why raw bytes instead of generated types

The program could use `declare_program!` with the DBC IDL, or a zero-copy struct. It reads three fields with `u64::from_le_bytes` and single bytes instead:

- It only needs three fields. A full struct would pull in every DBC type for nothing.
- DBC accounts are `repr(C)` zero-copy structs. Casting them with bytemuck needs correct alignment, and people have hit alignment panics deserializing Meteora zero-copy accounts on Mac: https://github.com/MeteoraAg/cpi-examples/issues/3. Reading bytes by offset has no alignment rules.
- No IDL codegen and no `bytemuck` dependency.
- With the exact-length check, a layout change fails loudly instead of silently reading the wrong field.

The cost is that the offsets are hand-maintained. The fixture tests guard them, and so does the 424-byte check.

### The `poolState` field path in the TypeScript SDK

The Meteora docs say:

> Both accounts store the active pool fields under `pool_state` in the IDL and `poolState` in the TypeScript SDK. Older integrations that read flat fields such as `pool.config`, `pool.baseMint`, or `pool.quoteReserve` must read `pool.poolState.config`, `pool.poolState.baseMint`, and `pool.poolState.quoteReserve`.

In bytes, nothing moved. `pool_state` is the only field of `VirtualPool`, and it starts right after the 8-byte discriminator. So `pool.poolState.quoteReserve` is the `u64` at byte 240 of the account (232 bytes into `pool_state`). The `pool-status` command reads it both ways and prints whether they agree.

## Gotchas

- **`TransferHookPool` is rejected.** It has the same 424-byte layout as `VirtualPool` but a different discriminator. This escrow accepts only the standard pool type, to keep the check list short. Supporting it would mean accepting a second discriminator.
- **The migration keeper runs on mainnet only.** On devnet a pool can sit at `migration_progress == 1` until someone uses the Manual Migrator (https://migrator.meteora.ag). While it sits there, neither `release` nor `refund` will succeed.
- **Anchor 1.x and duplicate mutable accounts.** The Anchor 1.0 notes say passing the same mutable account twice is a runtime error by default. In 1.2.2 that check only covers types that write back on exit (`Account`, `LazyAccount`, `InterfaceAccount`, `Migration`). It skips `UncheckedAccount` and `Signer`. I tested it: with the guard removed, an escrow where beneficiary and depositor are the same key still releases. `create_escrow` keeps the `BeneficiaryIsDepositor` check anyway. Paying yourself through an escrow makes no sense, and if `beneficiary` or `depositor` ever became typed `Account`s, the duplicate check would make `release` fail and lock the funds until the deadline. The depositor or the beneficiary calling `release` as `caller` works. Tests `beneficiary_can_release_itself` and `depositor_can_release_itself` cover this.
- **The DBC SDK brings its own Anchor.** `@meteora-ag/dynamic-bonding-curve-sdk` 2.0.1 depends on `@coral-xyz/anchor ^0.31.0`. The CLI uses `@anchor-lang/core` 1.2.2 for this program. Both load side by side. Don't pass objects from one to the other.
- **Error codes.** Anchor custom errors start at 6000. Logs show them in hex, so `0x1778` is 6008 (`NotGraduated`). The CLI prints the name for both this program's errors and DBC's.

| Code | Name |
|---|---|
| 6000 | `WrongPoolOwner` |
| 6001 | `WrongPoolSize` |
| 6002 | `WrongPoolDiscriminator` |
| 6003 | `UnsupportedPoolType` |
| 6004 | `ZeroAmount` |
| 6005 | `DeadlineInPast` |
| 6006 | `BeneficiaryIsDepositor` |
| 6007 | `PoolNotOnCurve` |
| 6008 | `NotGraduated` |
| 6009 | `DeadlineNotReached` |
| 6010 | `AlreadyGraduated` |

## Build and test

Versions used:

| Tool | Version |
|---|---|
| anchor-cli / anchor-lang | 1.2.2 |
| solana-cli (Agave) | 4.1.2 |
| rustc (host tests, from `rust-toolchain.toml`) | 1.89.0 |
| litesvm | 0.15.0 |
| Node / pnpm | 22.23.2 / 12.6.0 |

```sh
anchor build
cargo test
```

The tests load `target/deploy/dbc_graduation_escrow.so`, so run `anchor build` first. They need no Meteora binary. The program only reads the pool account, so a test writes a 424-byte account owned by the DBC program id with `svm.set_account`. The real devnet pools come from `fixtures/*.json`. Refresh them with `scripts/fetch_fixtures.sh`.

Output from a fresh clone:

```
     Running unittests src/lib.rs
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests/escrow.rs
test result: ok. 22 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.14s
     Running tests/fixtures.rs
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

On a fresh clone, `anchor build` creates a new program keypair and prints "Program ID mismatch detected". The build and tests still pass, because both use the ID in `declare_id!`. Before you deploy your own copy, run `anchor keys sync` so the source matches your keypair, then build again.

What the tests cover:

- Create against an on-curve pool: the escrow holds exactly `amount` plus rent, and the state is saved.
- Create fails for zero amount, a past deadline, beneficiary equal to depositor, and a pool that is migrated or has a completed curve. This includes the real migrated devnet pool.
- `release` on an on-curve pool, and at `migration_progress` 1 and 2, fails with `NotGraduated`.
- After the pool flips to `1/3`, `release` pays the beneficiary exactly `amount` and returns the rent to the depositor. It works when called by a third party, by the beneficiary and by the depositor.
- `refund` at the deadline fails with `DeadlineNotReached`. After the deadline it returns `amount` plus rent and closes the escrow.
- `refund` after the deadline fails with `AlreadyGraduated` for `(1, 3)`, `(0, 1)` and `(0, 2)`.
- A stranger cannot refund (Anchor `ConstraintSeeds`, 2006).
- Identical pool bytes owned by the System Program give `WrongPoolOwner`, on both `create_escrow` and `release`.
- `TransferHookPool` gives `UnsupportedPoolType`. An unknown discriminator gives `WrongPoolDiscriminator`. 423 and 425 bytes give `WrongPoolSize`.
- `Released` and `Refunded` events are decoded from the logs.
- The real devnet fixtures decode to the expected values. An end-to-end run creates an escrow against the real live pool, gets `NotGraduated`, then swaps in the real migrated pool's bytes and releases.

## CLI

The CLI lives in `client/`. It reads the IDL from `target/idl/`, so run `anchor build` first.

```sh
cd client
pnpm install
pnpm escrow pool-status <pool>
pnpm escrow create <pool> <beneficiary> <sol> <deadline>   # deadline: unix seconds, or +seconds from now
pnpm escrow release <escrow>
pnpm escrow refund <escrow>
pnpm escrow list [--all]
```

- RPC: devnet by default. Override with `--url <rpc>` or `ANCHOR_PROVIDER_URL`.
- Wallet: `~/.config/solana/id.json` by default. Override with `--keypair <path>` or `ANCHOR_WALLET`. `pool-status` and `list` need no wallet.
- `pool-status` uses the DBC SDK (`getPool`, `getPoolConfig`) and also decodes the raw bytes with the same offsets as the program.

`pool-status` on the two devnet pools (read-only):

```
pool                     1U6hc9wXXh72wCMsN1Fnces4ekGnw4U3qamp5K8XDd7
config                   DzzxW9bN7ss4nWDr1sLfKsw6LDgRqKwcR644yJBxZ6dx
quoteReserve             85140000000
migrationQuoteThreshold  85000000000
curve progress           100.16%
isMigrated               1
migrationProgress        3 (CreatedPool)
raw bytes @240/@305/@308 85140000000 / 1 / 3  (matches SDK)
escrow view              graduated: release() will pay the beneficiary
```

```
pool                     11iuqvcUBTL4FrqytcnJVoNgRoEh3mpDK2cLa41BV8n
config                   TrdhCoiinGpcKKU8DBBwVp6oqdXYCEBswkUsqGEDfn7
quoteReserve             19776406
migrationQuoteThreshold  64146929109
curve progress           0.03%
isMigrated               0
migrationProgress        0 (PreBondingCurve)
raw bytes @240/@305/@308 19776406 / 0 / 0  (matches SDK)
escrow view              on the curve: create_escrow() accepted, refund() possible after the deadline
```

### Local validator run

I have not deployed this to devnet. I ran the CLI against a local `solana-test-validator` that cloned both devnet pools, with throwaway keypairs:

```sh
solana-test-validator --reset --url devnet \
  --clone 1U6hc9wXXh72wCMsN1Fnces4ekGnw4U3qamp5K8XDd7 \
  --clone 11iuqvcUBTL4FrqytcnJVoNgRoEh3mpDK2cLa41BV8n \
  --bpf-program AdSBMECsHcocXpGbT4681Ma4MQwPTuEJY7ovLhEt1cu3 target/deploy/dbc_graduation_escrow.so
```

Create against the migrated pool is refused:

```
$ pnpm escrow create 1U6hc9wXXh72wCMsN1Fnces4ekGnw4U3qamp5K8XDd7 HSRHs4EVaPN9xDwR4RW1GS73y4j9Mf4ZBbHnRAxTv3f5 1 +3600
error: dbc-graduation-escrow error 6007 PoolNotOnCurve: Pool is no longer on the bonding curve
```

Create against the live pool, then release:

```
$ pnpm escrow create 11iuqvcUBTL4FrqytcnJVoNgRoEh3mpDK2cLa41BV8n HSRHs4EVaPN9xDwR4RW1GS73y4j9Mf4ZBbHnRAxTv3f5 0.5 +3600
escrow       EzDADLZSQX7E2kNDjHeJSapyCmMay2XKJnVCN7isFpsp  (0.50173304 SOL incl. rent)
  depositor   AxoKNLmtRftL9U7nMawnaBhGthAvb5oThp8cccZ7V1r1
  beneficiary HSRHs4EVaPN9xDwR4RW1GS73y4j9Mf4ZBbHnRAxTv3f5
  dbc_pool    11iuqvcUBTL4FrqytcnJVoNgRoEh3mpDK2cLa41BV8n
  amount      0.5 SOL
$ pnpm escrow release EzDADLZSQX7E2kNDjHeJSapyCmMay2XKJnVCN7isFpsp
error: dbc-graduation-escrow error 6008 NotGraduated: Pool has not graduated yet
```

Short deadline, then refund (a second throwaway wallet as depositor):

```
$ pnpm escrow create 11iuqvcUBTL4FrqytcnJVoNgRoEh3mpDK2cLa41BV8n AxoKNLmtRftL9U7nMawnaBhGthAvb5oThp8cccZ7V1r1 0.25 +5
escrow       6gKR4fQcvsejcv6yRB87KiBrGjmNbtnDDkV3XqxA4tNB  (0.25173304 SOL incl. rent)
$ pnpm escrow refund 6gKR4fQcvsejcv6yRB87KiBrGjmNbtnDDkV3XqxA4tNB
before:
  depositor   HSRHs4EVaPN9xDwR4RW1GS73y4j9Mf4ZBbHnRAxTv3f5  1.74826196 SOL
after:
  depositor   HSRHs4EVaPN9xDwR4RW1GS73y4j9Mf4ZBbHnRAxTv3f5  1.99999 SOL
```

The validator's clock follows block time, not your wall clock. The first refund attempt a few seconds after the deadline still returned `DeadlineNotReached`.

The live pool cannot graduate on a local validator, and an escrow can never be created against an already-migrated pool. So for the release path I restarted the validator with two accounts loaded with `--account`. The first was the escrow account above. The second was the live pool's address holding the migrated pool's real bytes. Then:

```
$ pnpm escrow release EzDADLZSQX7E2kNDjHeJSapyCmMay2XKJnVCN7isFpsp
before:
  beneficiary HSRHs4EVaPN9xDwR4RW1GS73y4j9Mf4ZBbHnRAxTv3f5  0 SOL
  depositor   AxoKNLmtRftL9U7nMawnaBhGthAvb5oThp8cccZ7V1r1  500000000 SOL
after:
  beneficiary HSRHs4EVaPN9xDwR4RW1GS73y4j9Mf4ZBbHnRAxTv3f5  0.5 SOL
  depositor   AxoKNLmtRftL9U7nMawnaBhGthAvb5oThp8cccZ7V1r1  500000000.00172806 SOL
```

The beneficiary got exactly 0.5 SOL. The depositor got the 0.00173304 SOL rent back, minus the 5,000-lamport fee for the release transaction it signed.

## Credits

- Meteora DBC docs: https://docs.meteora.ag/developer-guides/dbc and https://docs.meteora.ag/developer-guides/dbc/program/accounts
- The DBC IDL in `idls/dynamic_bonding_curve.json` comes from MeteoraAg/dynamic-bonding-curve-sdk (MIT), commit `a13081cb03131fc12a36eb6c4ebd04235ca5824b`. The program does not use it at build time. It is the reference for the offsets.
- No Meteora program source is included.

## Disclaimer

Learning project. Unaudited. Not for production.

## Licence

MIT. See [LICENSE](LICENSE).
