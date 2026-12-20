/**
 * The examplescode programs (--target mainnet) on a validator with mainnet's feature set and
 * Bunker's mainnet Vector + verifiers (see run.sh). Every pq signer is the dev wallet of a real
 * Bunker PQ vault, signing through Vector (Verify → Advance → Passthrough) with Falcon-512,
 * ML-DSA-44 or XMSS; ordinary Ed25519 wallets only pay, or are refused.
 *
 *   tsx tools/mainnet-rehearsal/e2e.ts [rpc] [payer.json]
 */
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { Connection, Keypair, LAMPORTS_PER_SOL, PublicKey, SYSVAR_CLOCK_PUBKEY, SYSVAR_RENT_PUBKEY, TransactionInstruction } from "@solana/web3.js";
import {
  createDeployer,
  deployerState,
  deriveBrowserSeed,
  fundDeployer,
  keygen,
  runAsDeployer,
  sendV1,
  type BunkerKey,
  type SchemeId,
  type Sent,
} from "@bunker/core";
import { decodeState, errorCode, errorName, findPda, instruction, pda, programId, type Idl, type PqSigner } from "../../clients/ts/bunkerlang.ts";

const [RPC = "http://127.0.0.1:28899", PAYER] = process.argv.slice(2);
const connection = new Connection(RPC, "confirmed");
const SOL = LAMPORTS_PER_SOL;
const root = new URL("../../", import.meta.url);
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const slot = async () => BigInt(await connection.getSlot("confirmed"));
const balance = async (k: PublicKey) => Number(await connection.getBalance(k, "confirmed"));

const idls: Record<string, Idl> = {};
for (const n of ["hello", "tipjar", "escrow", "poll", "config"]) {
  idls[n] = JSON.parse(readFileSync(new URL(`target/bunker/${n}-mainnet/idl.json`, root), "utf8"));
  assert.equal(idls[n].target, "mainnet");
}
const { hello, tipjar, escrow, poll, config } = idls;

const payer = PAYER
  ? await Keypair.fromSecretKey(Uint8Array.from(JSON.parse(readFileSync(PAYER, "utf8"))))
  : await Keypair.generate();
if (!PAYER) await connection.confirmTransaction(await connection.requestAirdrop(payer.publicKey, 100 * SOL), "confirmed");

// ---------------------------------------------------------------------------------- helpers

interface Vault {
  scheme: SchemeId;
  key: BunkerKey;
  signer: PqSigner;
}
const report: { what: string; scheme: string; signature: string; computeUnits?: number; bytes: number }[] = [];
const refusals: { what: string; error: string }[] = [];

/** A Bunker PQ vault: a Vector account holding the PQ key, and its dev wallet with `fund` SOL. */
async function vault(scheme: SchemeId, fund: number): Promise<Vault> {
  const key = keygen(scheme, deriveBrowserSeed({ scheme, context: "bunkerlang mainnet rehearsal" }));
  await createDeployer(connection, payer, key);
  const st = await deployerState(connection, key);
  assert.ok(st.ready, `${scheme} vault ready`);
  if (fund) await fundDeployer(connection, payer, st.system, fund * SOL);
  return { scheme, key, signer: { address: st.system, vector: st.vector } };
}

/** Events the transaction logged, by name. */
function events(idl: Idl, sent: Sent): string[] {
  return (sent.logs ?? [])
    .filter((l) => l.startsWith("Program data: "))
    .map((l) => Buffer.from(l.slice(14), "base64").subarray(0, 8).toString("hex"))
    .map((d) => idl.events.find((e: any) => e.discriminator === d)?.name)
    .filter(Boolean);
}

/** Runs `ix` signed by the vault's PQ key, through Vector. */
async function as(v: Vault, what: string, idl: Idl, ix: TransactionInstruction, event?: string) {
  const sent = await runAsDeployer(connection, payer, v.key, { instructions: [ix] });
  report.push({ what, scheme: v.scheme, signature: sent.signature, computeUnits: sent.computeUnits, bytes: sent.bytes });
  if (event) assert.ok(events(idl, sent).includes(event), `${what}: emits ${event}`);
  console.log(`  ok  ${what} (${v.scheme}): ${sent.computeUnits} CU, ${sent.bytes} B tx`);
  return sent;
}

/** Sends `ix` in an ordinary transaction (Ed25519 signers only). */
async function plain(what: string, ix: TransactionInstruction, signers: Keypair[]) {
  const sent = await sendV1(connection, [ix], signers);
  report.push({ what, scheme: "ed25519", signature: sent.signature, computeUnits: sent.computeUnits, bytes: sent.bytes });
  console.log(`  ok  ${what} (ed25519): ${sent.computeUnits} CU`);
  return sent;
}

async function refused(what: string, idl: Idl, p: Promise<unknown>, want: string) {
  try {
    await p;
  } catch (e) {
    const code = errorCode(e);
    const name = code === undefined ? undefined : errorName(idl, code);
    if (name !== want) throw new Error(`${what}: expected ${want}, got ${name ?? "no program error"}:\n${String((e as any)?.message ?? e).slice(0, 1500)}`);
    refusals.push({ what, error: want });
    console.log(`  no  ${what}: ${want} (0x${code!.toString(16)})`);
    return;
  }
  throw new Error(`${what}: went through, expected ${want}`);
}

const state = async (idl: Idl, name: string, a: PublicKey) => decodeState(idl, name, new Uint8Array((await connection.getAccountInfo(a, "confirmed"))!.data));

// ---------------------------------------------------------------------------------- vaults

console.log("vaults (Vector accounts created and keys written on chain):");
const A = await vault("falcon512", 3);
const B = await vault("mldsa44", 3);
const X = await vault("xmss", 0);
for (const v of [A, B, X]) console.log(`  ${v.scheme}: dev wallet ${v.signer.address.toBase58()}`);

// ---------------------------------------------------------------------------------- hello

console.log("hello:");
for (const v of [A, B, X]) await as(v, "hello.say_hello", hello, instruction(hello, "say_hello", { user: v.signer }), "Hello");
const ed = await Keypair.generate();
await connection.confirmTransaction(await connection.requestAirdrop(ed.publicKey, 2 * SOL), "confirmed");
const posing = (v: Vault): PqSigner => ({ address: ed.publicKey, vector: v.signer.vector });
await refused("hello by an Ed25519 wallet, naming a real vault", hello, plain("-", instruction(hello, "say_hello", { user: posing(A) }), [payer, ed]), "NotPqSigner");
await refused(
  "hello by a vault, naming another vault's Vector account",
  hello,
  as(A, "-", hello, instruction(hello, "say_hello", { user: { address: A.signer.address, vector: B.signer.vector! } })),
  "NotPqSigner"
);

// ---------------------------------------------------------------------------------- tipjar

console.log("tipjar:");
await as(A, "tipjar.open", tipjar, instruction(tipjar, "open", { owner: A.signer }));
const jar = pda(tipjar, "open", "jar", { owner: A.signer });
await plain("tipjar.tip", instruction(tipjar, "tip", { tipper: payer.publicKey, jar }, { amount: 0.25 * SOL }), [payer]);
await plain("tipjar.tip", instruction(tipjar, "tip", { tipper: ed.publicKey, jar }, { amount: 0.05 * SOL }), [payer, ed]);
let j = await state(tipjar, "Jar", jar);
assert.equal(j.tips, 2n);
assert.equal(j.total, BigInt(0.3 * SOL));
await refused("tipjar.withdraw by another vault", tipjar, as(B, "-", tipjar, instruction(tipjar, "withdraw", { owner: B.signer, jar }, { amount: 1 })), "WrongSeeds");
await refused("tipjar.withdraw by an Ed25519 wallet", tipjar, plain("-", instruction(tipjar, "withdraw", { owner: posing(A), jar }, { amount: 1 }), [payer, ed]), "NotPqSigner");
const before = await balance(A.signer.address);
await as(A, "tipjar.withdraw", tipjar, instruction(tipjar, "withdraw", { owner: A.signer, jar }, { amount: 0.3 * SOL }), "Withdrawn");
assert.equal(await balance(A.signer.address), before + 0.3 * SOL);

// ---------------------------------------------------------------------------------- escrow

console.log("escrow:");
const deadline = (await slot()) + 1_000n;
await as(A, "escrow.make", escrow, instruction(escrow, "make", { maker: A.signer }, { seq: 1, taker: B.signer.address, amount: 0.2 * SOL, deadline }), "Made");
const e1 = pda(escrow, "make", "escrow", { maker: A.signer }, { seq: 1 });
await refused("escrow.refund before the deadline", escrow, as(A, "-", escrow, instruction(escrow, "refund", { maker: A.signer, escrow: e1 })), "BeforeDeadline");
const bBefore = await balance(B.signer.address);
await as(B, "escrow.claim", escrow, instruction(escrow, "claim", { taker: B.signer, escrow: e1 }), "Claimed");
assert.equal(await balance(B.signer.address), bBefore + 0.2 * SOL);
await refused("escrow.claim twice", escrow, as(B, "-", escrow, instruction(escrow, "claim", { taker: B.signer, escrow: e1 })), "Settled");
const soon = (await slot()) + 12n;
await as(A, "escrow.make", escrow, instruction(escrow, "make", { maker: A.signer }, { seq: 2, taker: B.signer.address, amount: 0.1 * SOL, deadline: soon }));
const e2 = pda(escrow, "make", "escrow", { maker: A.signer }, { seq: 2 });
while ((await slot()) < soon + 2n) await sleep(400);
await refused("escrow.claim after the deadline", escrow, as(B, "-", escrow, instruction(escrow, "claim", { taker: B.signer, escrow: e2 })), "PastDeadline");
await as(A, "escrow.refund", escrow, instruction(escrow, "refund", { maker: A.signer, escrow: e2 }), "Refunded");

// ---------------------------------------------------------------------------------- poll

console.log("poll:");
await as(A, "poll.create", poll, instruction(poll, "create", { creator: A.signer }, { seq: 1, ends: (await slot()) + 5_000n }), "Created");
const pl = pda(poll, "create", "poll", { creator: A.signer }, { seq: 1 });
await as(A, "poll.vote", poll, instruction(poll, "vote", { voter: A.signer, poll: pl }, { approve: true }), "Voted");
await as(B, "poll.vote", poll, instruction(poll, "vote", { voter: B.signer, poll: pl }, { approve: false }), "Voted");
await refused("poll.vote twice", poll, as(B, "-", poll, instruction(poll, "vote", { voter: B.signer, poll: pl }, { approve: true })), "AlreadyInitialized");
await refused("poll.vote by an Ed25519 wallet", poll, plain("-", instruction(poll, "vote", { voter: posing(A), poll: pl }, { approve: true }), [payer, ed]), "NotPqSigner");
const tally = await state(poll, "Poll", pl);
assert.deepEqual([tally.yes, tally.no], [1n, 1n]);

// ---------------------------------------------------------------------------------- config

console.log("config:");
await as(A, "config.init", config, instruction(config, "init", { admin: A.signer }, { fee_bps: 100 }), "FeeSet");
const cfg = pda(config, "init", "config", { admin: A.signer });
await as(A, "config.set_fee", config, instruction(config, "set_fee", { admin: A.signer, config: cfg }, { fee_bps: 250 }), "FeeSet");
await refused("config.set_fee above the cap", config, as(A, "-", config, instruction(config, "set_fee", { admin: A.signer, config: cfg }, { fee_bps: 1001 })), "FeeTooHigh");
await as(A, "config.propose_admin", config, instruction(config, "propose_admin", { admin: A.signer, config: cfg }, { next: B.signer.address }), "AdminProposed");
await as(B, "config.accept_admin", config, instruction(config, "accept_admin", { pending: B.signer, config: cfg }), "AdminChanged");
await refused("config.set_fee by the old admin", config, as(A, "-", config, instruction(config, "set_fee", { admin: A.signer, config: cfg }, { fee_bps: 5 })), "HasOne");
await as(B, "config.set_fee", config, instruction(config, "set_fee", { admin: B.signer, config: cfg }, { fee_bps: 5 }), "FeeSet");
const c = await state(config, "Config", cfg);
assert.ok(c.admin.equals(B.signer.address));
assert.equal(c.fee_bps, 5n);

// ---------------------------------------------------------------------------------- upgrades

// The deploy key is Ed25519: while it can upgrade a program, it can rewrite every PQ check. Hand
// hello's upgrade authority to the Falcon-512 vault, then upgrade it with a PQ signature only.
console.log("upgrade authority:");
const LOADER = new PublicKey("BPFLoaderUpgradeab1e11111111111111111111111");
const cli = (...args: string[]) => execFileSync("solana", ["-u", RPC, "--keypair", PAYER!, ...args], { encoding: "utf8" });
const helloId = programId(hello);
const helloSo = new URL("target/bunker/hello-mainnet/deploy/hello.so", root).pathname;
cli("program", "set-upgrade-authority", helloId.toBase58(), "--new-upgrade-authority", A.signer.address.toBase58(), "--skip-new-upgrade-authority-signer-check");
const shown = cli("program", "show", helloId.toBase58());
assert.ok(shown.includes(`Authority: ${A.signer.address.toBase58()}`), shown);
console.log(`  ok  hello's upgrade authority is the Falcon-512 vault's dev wallet`);
const buffer = /Buffer: (\w+)/.exec(cli("program", "write-buffer", helloSo))![1];
cli("program", "set-buffer-authority", buffer, "--new-buffer-authority", A.signer.address.toBase58());
const upgradeIx = (authority: PublicKey) =>
  new TransactionInstruction({
    programId: LOADER,
    keys: [
      { pubkey: findPda(LOADER, [helloId.toBytes()])[0], isSigner: false, isWritable: true },
      { pubkey: helloId, isSigner: false, isWritable: true },
      { pubkey: new PublicKey(buffer), isSigner: false, isWritable: true },
      { pubkey: payer.publicKey, isSigner: false, isWritable: true },
      { pubkey: SYSVAR_RENT_PUBKEY, isSigner: false, isWritable: false },
      { pubkey: SYSVAR_CLOCK_PUBKEY, isSigner: false, isWritable: false },
      { pubkey: authority, isSigner: true, isWritable: false },
    ],
    data: Uint8Array.of(3, 0, 0, 0) as any,
  });
// The old Ed25519 authority can't upgrade any more.
try {
  await sendV1(connection, [upgradeIx(payer.publicKey)], [payer]);
  throw new Error("the Ed25519 deploy key upgraded hello");
} catch (e: any) {
  assert.ok(/IncorrectAuthority|incorrect authority|0x7|Incorrect/i.test(String(e?.message)), String(e?.message).slice(0, 800));
  refusals.push({ what: "upgrade hello with the old Ed25519 key", error: "IncorrectAuthority" });
  console.log("  no  upgrade hello with the old Ed25519 key: IncorrectAuthority");
}
const slotBefore = await slot();
await as(A, "upgrade hello (loader-v3 Upgrade through Vector)", hello, upgradeIx(A.signer.address));
const after = cli("program", "show", helloId.toBase58());
const lastDeployed = BigInt(/Last Deployed In Slot: (\d+)/.exec(after)![1]);
assert.ok(lastDeployed >= slotBefore, after);
await sleep(1000);
await as(A, "hello.say_hello after the PQ-signed upgrade", hello, instruction(hello, "say_hello", { user: A.signer }), "Hello");

// ---------------------------------------------------------------------------------- report

const out = new URL("target/rehearsal/", root);
mkdirSync(out, { recursive: true });
writeFileSync(
  new URL("mainnet-report.json", out),
  JSON.stringify({ rpc: RPC, at: new Date().toISOString(), programs: Object.fromEntries(Object.entries(idls).map(([n, i]) => [n, i.address])), report, refusals }, null, 2) + "\n"
);
console.log(`\nall passed: ${report.length} transactions landed (${report.filter((r) => r.scheme !== "ed25519").length} PQ-signed), ${refusals.length} refused as expected`);
