import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { parseArgs } from "node:util";
import anchor, { type Idl } from "@anchor-lang/core";
import {
  DynamicBondingCurveClient,
  DynamicBondingCurveIdl,
} from "@meteora-ag/dynamic-bonding-curve-sdk";
import { Connection, Keypair, LAMPORTS_PER_SOL, PublicKey } from "@solana/web3.js";
import BN from "bn.js";
import type { DbcGraduationEscrow } from "../../target/types/dbc_graduation_escrow.js";

const { AnchorProvider, Program, Wallet } = anchor;

// Must match programs/dbc-graduation-escrow/src/dbc.rs.
const DBC_PROGRAM_ID = new PublicKey("dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN");
const VIRTUAL_POOL_DISCRIMINATOR = [213, 224, 5, 209, 98, 69, 119, 92];
const POOL_ACCOUNT_LEN = 424;
const QUOTE_RESERVE_OFFSET = 240;
const IS_MIGRATED_OFFSET = 305;
const MIGRATION_PROGRESS_OFFSET = 308;
const MIGRATION_PROGRESS = ["PreBondingCurve", "PostBondingCurve", "LockedVesting", "CreatedPool"];

const USAGE = `usage: pnpm escrow <command> [--url <rpc>] [--keypair <path>]
  pool-status <pool>
  create <pool> <beneficiary> <sol> <deadline: unix seconds or +seconds>
  release <escrow>
  refund <escrow>
  list [--all]`;

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    url: { type: "string", default: process.env.ANCHOR_PROVIDER_URL ?? "https://api.devnet.solana.com" },
    keypair: { type: "string", default: process.env.ANCHOR_WALLET ?? `${homedir()}/.config/solana/id.json` },
    all: { type: "boolean", default: false },
  },
});
const [command, ...args] = positionals;

const connection = new Connection(values.url, "confirmed");
const idl = JSON.parse(
  readFileSync(new URL("../../target/idl/dbc_graduation_escrow.json", import.meta.url), "utf8"),
) as DbcGraduationEscrow;

function loadWallet(required: boolean): InstanceType<typeof Wallet> {
  try {
    const secret = Uint8Array.from(JSON.parse(readFileSync(values.keypair, "utf8")));
    return new Wallet(Keypair.fromSecretKey(secret));
  } catch (e) {
    if (required) throw new Error(`cannot read keypair ${values.keypair}: ${(e as Error).message}`);
    return new Wallet(Keypair.generate()); // read-only commands never sign
  }
}

const needsSigner = ["create", "release", "refund"].includes(command ?? "");
const wallet = loadWallet(needsSigner);
const program = new Program<DbcGraduationEscrow>(idl, new AnchorProvider(connection, wallet, { commitment: "confirmed" }));

const sol = (lamports: number | BN) => `${Number(lamports.toString()) / LAMPORTS_PER_SOL} SOL`;

function pubkey(arg: string | undefined, name: string): PublicKey {
  if (!arg) throw new Error(`missing <${name}>\n${USAGE}`);
  return new PublicKey(arg);
}

function lamports(arg: string | undefined): BN {
  if (!arg || !/^\d+(\.\d{1,9})?$/.test(arg)) throw new Error("give an amount in SOL, e.g. 0.5");
  const [whole, frac = ""] = arg.split(".");
  return new BN(whole).mul(new BN(LAMPORTS_PER_SOL)).add(new BN(frac.padEnd(9, "0")));
}

function deadline(arg: string | undefined): BN {
  if (!arg || !/^\+?\d+$/.test(arg)) throw new Error("give a deadline: unix seconds, or +seconds from now");
  const now = Math.floor(Date.now() / 1000);
  return new BN(arg.startsWith("+") ? now + Number(arg.slice(1)) : Number(arg));
}

function escrowAddress(depositor: PublicKey, pool: PublicKey): PublicKey {
  return PublicKey.findProgramAddressSync(
    [Buffer.from("escrow"), depositor.toBuffer(), pool.toBuffer()],
    program.programId,
  )[0];
}

/// The same checks and offsets as the on-chain program, done in TypeScript.
function decodeRaw(owner: PublicKey, data: Buffer) {
  if (!owner.equals(DBC_PROGRAM_ID)) throw new Error(`owner is ${owner.toBase58()}, not DBC`);
  if (data.length !== POOL_ACCOUNT_LEN) throw new Error(`length ${data.length}, expected ${POOL_ACCOUNT_LEN}`);
  if (!VIRTUAL_POOL_DISCRIMINATOR.every((b, i) => data[i] === b)) throw new Error("not a VirtualPool");
  return {
    quoteReserve: data.readBigUInt64LE(QUOTE_RESERVE_OFFSET),
    isMigrated: data[IS_MIGRATED_OFFSET],
    migrationProgress: data[MIGRATION_PROGRESS_OFFSET],
  };
}

async function poolStatus(pool: PublicKey) {
  const dbc = new DynamicBondingCurveClient(connection, "confirmed");
  const state = await dbc.state.getPool(pool);
  if (!state) throw new Error(`no DBC pool at ${pool.toBase58()}`);
  // Fields live under poolState, not on the top-level object.
  const ps = state.poolState;
  const config = await dbc.state.getPoolConfig(ps.config);

  console.log(`pool                     ${pool.toBase58()}`);
  console.log(`config                   ${ps.config.toBase58()}`);
  console.log(`quoteReserve             ${ps.quoteReserve.toString()}`);
  if (config) {
    const threshold = config.migrationQuoteThreshold;
    const pct = threshold.isZero() ? 0 : ps.quoteReserve.muln(10000).div(threshold).toNumber() / 100;
    console.log(`migrationQuoteThreshold  ${threshold.toString()}`);
    console.log(`curve progress           ${pct}%`);
  } else {
    console.log(`migrationQuoteThreshold  (config account not found on this cluster)`);
  }
  console.log(`isMigrated               ${ps.isMigrated}`);
  console.log(`migrationProgress        ${ps.migrationProgress} (${MIGRATION_PROGRESS[ps.migrationProgress]})`);

  const info = await connection.getAccountInfo(pool);
  const raw = decodeRaw(info!.owner, info!.data);
  const agree =
    raw.quoteReserve.toString() === ps.quoteReserve.toString() &&
    raw.isMigrated === ps.isMigrated &&
    raw.migrationProgress === ps.migrationProgress;
  console.log(
    `raw bytes @240/@305/@308 ${raw.quoteReserve} / ${raw.isMigrated} / ${raw.migrationProgress}` +
      `  (${agree ? "matches SDK" : "DOES NOT MATCH SDK"})`,
  );
  const verdict =
    raw.isMigrated === 1 && raw.migrationProgress === 3
      ? "graduated: release() will pay the beneficiary"
      : raw.isMigrated === 0 && raw.migrationProgress === 0
        ? "on the curve: create_escrow() accepted, refund() possible after the deadline"
        : "curve complete, migration pending: release() and refund() both wait";
  console.log(`escrow view              ${verdict}`);
}

async function printEscrow(address: PublicKey) {
  const e = await program.account.escrow.fetch(address);
  const balance = await connection.getBalance(address);
  console.log(`escrow       ${address.toBase58()}  (${sol(balance)} incl. rent)`);
  console.log(`  depositor   ${e.depositor.toBase58()}`);
  console.log(`  beneficiary ${e.beneficiary.toBase58()}`);
  console.log(`  dbc_pool    ${e.dbcPool.toBase58()}`);
  console.log(`  amount      ${sol(e.amount)}`);
  console.log(`  deadline    ${new Date(e.deadlineTs.toNumber() * 1000).toISOString()}`);
}

async function balances(keys: Record<string, PublicKey>) {
  for (const [name, key] of Object.entries(keys)) {
    console.log(`  ${name.padEnd(11)} ${key.toBase58()}  ${sol(await connection.getBalance(key))}`);
  }
}

async function run() {
  switch (command) {
    case "pool-status":
      return poolStatus(pubkey(args[0], "pool"));

    case "create": {
      const pool = pubkey(args[0], "pool");
      const beneficiary = pubkey(args[1], "beneficiary");
      const escrow = escrowAddress(wallet.publicKey, pool);
      const sig = await program.methods
        .createEscrow(lamports(args[2]), deadline(args[3]))
        .accountsPartial({ depositor: wallet.publicKey, beneficiary, dbcPool: pool, escrow })
        .rpc();
      console.log(`tx ${sig}`);
      return printEscrow(escrow);
    }

    case "release": {
      const escrow = pubkey(args[0], "escrow");
      const e = await program.account.escrow.fetch(escrow);
      const keys = { beneficiary: e.beneficiary, depositor: e.depositor };
      console.log("before:");
      await balances(keys);
      const sig = await program.methods
        .release()
        .accountsPartial({ caller: wallet.publicKey, escrow, dbcPool: e.dbcPool, ...keys })
        .rpc();
      console.log(`tx ${sig}\nafter:`);
      return balances(keys);
    }

    case "refund": {
      const escrow = pubkey(args[0], "escrow");
      const e = await program.account.escrow.fetch(escrow);
      console.log("before:");
      await balances({ depositor: e.depositor });
      const sig = await program.methods
        .refund()
        .accountsPartial({ depositor: wallet.publicKey, escrow, dbcPool: e.dbcPool })
        .rpc();
      console.log(`tx ${sig}\nafter:`);
      return balances({ depositor: e.depositor });
    }

    case "list": {
      // depositor is the first field after the 8-byte discriminator.
      const filters = values.all ? [] : [{ memcmp: { offset: 8, bytes: wallet.publicKey.toBase58() } }];
      const all = await program.account.escrow.all(filters);
      if (all.length === 0) console.log("no escrows found");
      for (const { publicKey } of all) await printEscrow(publicKey);
      return;
    }

    default:
      console.log(USAGE);
      process.exitCode = command ? 1 : 0;
  }
}

/// Custom program errors are 6000 + index. Look the code up in our IDL and DBC's.
function explain(e: unknown): string {
  const text = String((e as Error)?.message ?? e);
  const logs: string[] = (e as { logs?: string[]; transactionLogs?: string[] }).logs ??
    (e as { transactionLogs?: string[] }).transactionLogs ?? [];
  const hex = text.match(/custom program error: (0x[0-9a-f]+)/i)?.[1];
  const named = text.match(/Error Code: (\w+)\. Error Number: (\d+)/);
  const code = named ? Number(named[2]) : hex ? parseInt(hex, 16) : undefined;
  if (code === undefined) return text;
  const failing = logs.find((l) => l.includes("failed: custom program error")) ?? "";
  const tables = [
    { name: "dbc-graduation-escrow", errors: (idl as Idl).errors ?? [] },
    { name: "dynamic-bonding-curve", errors: (DynamicBondingCurveIdl as Idl).errors ?? [] },
  ];
  const table = failing.includes(DBC_PROGRAM_ID.toBase58()) ? [tables[1]] : tables;
  for (const t of table) {
    const hit = t.errors.find((x) => x.code === code);
    if (hit) return `${t.name} error ${code} ${hit.name}: ${hit.msg ?? ""}`;
  }
  return `${text} (code ${code})`;
}

run().catch((e) => {
  console.error(`error: ${explain(e)}`);
  process.exitCode = 1;
});
