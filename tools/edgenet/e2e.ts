/**
 * The examplescode programs (--target edgenet) on Solana edgenet, with SIMD-0759 ML-DSA-44
 * wallets signing v2 transactions. Run after tools/deploy.sh edgenet. Each run makes fresh
 * wallets (keys/edgenet/<run>/), so it can be repeated.
 *
 *   tsx tools/edgenet/e2e.ts            the flows; landed tx IDs go to deployments/edgenet-run-*.json
 *   tsx tools/edgenet/e2e.ts admin      prints (creating it if needed) the ML-DSA-44 admin that
 *                                       deploy.sh makes the programs' upgrade authority
 *
 * Refusals are checked by simulation (a refused transaction would only burn a fee).
 */
import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { PublicKey as PublicKeyV1, TransactionInstruction as InstructionV1 } from "@solana/web3-v1";
import { PublicKey, type TransactionInstruction } from "@solana/web3.js";
import { edgenet, fromHex, toHex } from "@bunker/core";
import { decodeState, errorName, instruction, pda, type Idl, type PqSigner } from "../../clients/ts/bunkerlang.ts";

const { EdgenetRpc, MlDsa44Signer, Ed25519TypedSigner, buildV2, EDGENET_GENESIS } = edgenet;
type Wallet = InstanceType<typeof MlDsa44Signer>;
type Signer = Wallet | InstanceType<typeof Ed25519TypedSigner>;

const root = new URL("../../", import.meta.url);
const KEYS = new URL("keys/edgenet/", root);
const rpc = new EdgenetRpc(process.env.EDGENET_RPC);
const SOL = 1_000_000_000;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** An ML-DSA-44 wallet saved as keys/edgenet/<name>.mldsa44.json (same format as bunker/sol's). */
function wallet(name: string): Wallet {
  const file = new URL(`${name}.mldsa44.json`, KEYS);
  if (existsSync(file)) {
    const j = JSON.parse(readFileSync(file, "utf8"));
    const w = MlDsa44Signer.fromSeed(fromHex(j.seed));
    assert.equal(w.address.toBase58(), j.address, `${name}: seed doesn't derive its address`);
    return w;
  }
  mkdirSync(new URL(".", file), { recursive: true, mode: 0o700 });
  const w = MlDsa44Signer.generate();
  const j = { scheme: "ml-dsa-44", seed: toHex(w.seed), address: w.address.toBase58(), bump: w.bump, cluster: "edgenet", created: new Date().toISOString() };
  writeFileSync(file, JSON.stringify(j, null, 2) + "\n", { mode: 0o600 });
  chmodSync(file, 0o600);
  return w;
}

if (process.argv[2] === "admin") {
  console.log(wallet("admin").address.toBase58());
  process.exit(0);
}

const genesis = await rpc.genesisHash();
if (genesis !== EDGENET_GENESIS) console.warn(`edgenet genesis is ${genesis}, not ${EDGENET_GENESIS}: the cluster was reset; redeploy first`);

const idls: Record<string, Idl> = {};
for (const n of ["hello", "tipjar", "escrow", "poll", "config"]) {
  idls[n] = JSON.parse(readFileSync(new URL(`target/bunker/${n}-edgenet/idl.json`, root), "utf8"));
  assert.equal(idls[n].target, "edgenet");
  assert.ok(await rpc.accountInfo(new PublicKeyV1(idls[n].address)), `${n} isn't deployed on edgenet: run tools/deploy.sh edgenet`);
}
const { hello, tipjar, escrow, poll, config } = idls;

// ---------------------------------------------------------------------------------- helpers

const run = new Date().toISOString().replace(/[:.]/g, "-");
const [alice, bob, carol] = ["alice", "bob", "carol"].map((n) => wallet(`${run}/${n}`));
const plainWallet = new Ed25519TypedSigner(crypto.getRandomValues(new Uint8Array(32)));
const pq = (w: Wallet): PqSigner => ({ address: new PublicKey(w.address.toBase58()), proof: w.pqProof });
const key = (k: { toBase58(): string }) => new PublicKey(k.toBase58());
const toV1 = (ix: TransactionInstruction) =>
  new InstructionV1({
    programId: new PublicKeyV1(ix.programId.toBase58()),
    keys: ix.keys.map((k) => ({ pubkey: new PublicKeyV1(k.pubkey.toBase58()), isSigner: k.isSigner, isWritable: k.isWritable })),
    data: Buffer.from(ix.data),
  });
const slot = async () => BigInt(await rpc.call<number>("getSlot", [{ commitment: "confirmed" }]));
const landed: { what: string; signer: string; txid: string; bytes: number; computeUnits?: number }[] = [];
const refusals: { what: string; error: string }[] = [];

function eventsIn(idl: Idl, logs: string[]): string[] {
  return logs
    .filter((l) => l.startsWith("Program data: "))
    .map((l) => Buffer.from(l.slice(14), "base64").subarray(0, 8).toString("hex"))
    .map((d) => idl.events.find((e: any) => e.discriminator === d)?.name)
    .filter(Boolean);
}

/** Signs `ix` (v2 transaction, `signers[0]` pays), simulates it, then lands it. */
async function send(what: string, idl: Idl, ix: TransactionInstruction, signers: Signer[], event?: string) {
  const { blockhash, lastValidBlockHeight } = await rpc.latestBlockhash();
  const tx = buildV2([toV1(ix)], signers, blockhash);
  const sim = await rpc.simulate(tx);
  if (sim.err) throw new Error(`${what}: simulation failed: ${JSON.stringify(sim.err)}\n${sim.logs.join("\n")}`);
  // The edgenet RPC keeps no logs for landed transactions: events come from the simulation.
  if (event) assert.ok(eventsIn(idl, sim.logs).includes(event), `${what}: emits ${event}`);
  const l = await rpc.sendAndConfirm(tx, lastValidBlockHeight);
  if (l.err) throw new Error(`${what}: landed with error ${JSON.stringify(l.err)} (${l.txid})`);
  const kind = signers[0] instanceof Ed25519TypedSigner ? "ed25519" : "ml-dsa-44";
  landed.push({ what, signer: kind, txid: l.txid, bytes: tx.bytes.length, computeUnits: sim.unitsConsumed });
  console.log(`  ok  ${what} (${kind}): ${sim.unitsConsumed} CU, ${tx.bytes.length} B, tx ${l.txid.slice(0, 16)}…`);
}

/** Expects the program to refuse `ix` with `want` (checked by simulating the signed transaction). */
async function refused(what: string, idl: Idl, ix: TransactionInstruction, signers: Signer[], want: string) {
  const { blockhash } = await rpc.latestBlockhash();
  const sim = await rpc.simulate(buildV2([toV1(ix)], signers, blockhash));
  const code = (sim.err as any)?.InstructionError?.[1]?.Custom;
  const name = code === undefined ? undefined : errorName(idl, code);
  if (name !== want) throw new Error(`${what}: expected ${want}, got ${JSON.stringify(sim.err)}\n${sim.logs.join("\n")}`);
  refusals.push({ what, error: want });
  console.log(`  no  ${what}: ${want} (0x${code.toString(16)})`);
}

const state = async (idl: Idl, name: string, a: PublicKey) =>
  decodeState(idl, name, new Uint8Array((await rpc.accountInfo(new PublicKeyV1(a.toBase58())))!.data));

// ---------------------------------------------------------------------------------- wallets

console.log(`run ${run}: ML-DSA-44 wallets in keys/edgenet/${run}/`);
for (const w of [alice, bob, carol, plainWallet]) await rpc.airdrop(w.address, 5 * SOL);
for (const [n, w] of [["alice", alice], ["bob", bob], ["carol", carol]] as const) console.log(`  ${n}: ${w.address.toBase58()}`);
console.log(`  plain Ed25519 wallet: ${plainWallet.address.toBase58()}`);
const posing: PqSigner = { address: key(plainWallet.address), proof: alice.pqProof };

// ---------------------------------------------------------------------------------- hello

console.log("hello:");
await send("hello.say_hello", hello, instruction(hello, "say_hello", { user: pq(alice) }), [alice], "Hello");
await send("hello.say_hello", hello, instruction(hello, "say_hello", { user: pq(bob) }), [bob], "Hello");
await refused("hello by an Ed25519 wallet, with alice's proof", hello, instruction(hello, "say_hello", { user: posing }), [plainWallet], "NotPqSigner");

// ---------------------------------------------------------------------------------- tipjar

console.log("tipjar:");
await send("tipjar.open", tipjar, instruction(tipjar, "open", { owner: pq(alice) }), [alice]);
const jar = pda(tipjar, "open", "jar", { owner: pq(alice) });
await send("tipjar.tip", tipjar, instruction(tipjar, "tip", { tipper: key(plainWallet.address), jar }, { amount: 0.25 * SOL }), [plainWallet], "Tipped");
await send("tipjar.tip", tipjar, instruction(tipjar, "tip", { tipper: key(bob.address), jar }, { amount: 0.05 * SOL }), [bob], "Tipped");
assert.equal((await state(tipjar, "Jar", jar)).total, BigInt(0.3 * SOL));
await refused("tipjar.withdraw by bob", tipjar, instruction(tipjar, "withdraw", { owner: pq(bob), jar }, { amount: 1 }), [bob], "WrongSeeds");
await refused("tipjar.withdraw by an Ed25519 wallet", tipjar, instruction(tipjar, "withdraw", { owner: posing, jar }, { amount: 1 }), [plainWallet], "NotPqSigner");
await send("tipjar.withdraw", tipjar, instruction(tipjar, "withdraw", { owner: pq(alice), jar }, { amount: 0.3 * SOL }), [alice], "Withdrawn");

// ---------------------------------------------------------------------------------- escrow

console.log("escrow:");
await send("escrow.make", escrow, instruction(escrow, "make", { maker: pq(alice) }, { seq: 1, taker: key(bob.address), amount: 0.2 * SOL, deadline: (await slot()) + 10_000n }), [alice], "Made");
const e1 = pda(escrow, "make", "escrow", { maker: pq(alice) }, { seq: 1 });
await refused("escrow.refund before the deadline", escrow, instruction(escrow, "refund", { maker: pq(alice), escrow: e1 }), [alice], "BeforeDeadline");
await refused("escrow.claim by carol", escrow, instruction(escrow, "claim", { taker: pq(carol), escrow: e1 }), [carol], "HasOne");
await send("escrow.claim", escrow, instruction(escrow, "claim", { taker: pq(bob), escrow: e1 }), [bob], "Claimed");
await refused("escrow.claim twice", escrow, instruction(escrow, "claim", { taker: pq(bob), escrow: e1 }), [bob], "Settled");
const soon = (await slot()) + 40n;
await send("escrow.make", escrow, instruction(escrow, "make", { maker: pq(alice) }, { seq: 2, taker: key(bob.address), amount: 0.1 * SOL, deadline: soon }), [alice]);
const e2 = pda(escrow, "make", "escrow", { maker: pq(alice) }, { seq: 2 });
while ((await slot()) < soon + 2n) await sleep(500);
await refused("escrow.claim after the deadline", escrow, instruction(escrow, "claim", { taker: pq(bob), escrow: e2 }), [bob], "PastDeadline");
await send("escrow.refund", escrow, instruction(escrow, "refund", { maker: pq(alice), escrow: e2 }), [alice], "Refunded");

// ---------------------------------------------------------------------------------- poll

console.log("poll:");
await send("poll.create", poll, instruction(poll, "create", { creator: pq(alice) }, { seq: 1, ends: (await slot()) + 50_000n }), [alice], "Created");
const pl = pda(poll, "create", "poll", { creator: pq(alice) }, { seq: 1 });
for (const [w, approve] of [[alice, true], [bob, false], [carol, true]] as const)
  await send("poll.vote", poll, instruction(poll, "vote", { voter: pq(w), poll: pl }, { approve }), [w], "Voted");
await refused("poll.vote twice", poll, instruction(poll, "vote", { voter: pq(bob), poll: pl }, { approve: true }), [bob], "AlreadyInitialized");
await refused("poll.vote by an Ed25519 wallet", poll, instruction(poll, "vote", { voter: posing, poll: pl }, { approve: true }), [plainWallet], "NotPqSigner");
const tally = await state(poll, "Poll", pl);
assert.deepEqual([tally.yes, tally.no], [2n, 1n]);

// ---------------------------------------------------------------------------------- config

console.log("config:");
await send("config.init", config, instruction(config, "init", { admin: pq(alice) }, { fee_bps: 100 }), [alice], "FeeSet");
const cfg = pda(config, "init", "config", { admin: pq(alice) });
await send("config.set_fee", config, instruction(config, "set_fee", { admin: pq(alice), config: cfg }, { fee_bps: 250 }), [alice], "FeeSet");
await refused("config.set_fee above the cap", config, instruction(config, "set_fee", { admin: pq(alice), config: cfg }, { fee_bps: 1001 }), [alice], "FeeTooHigh");
await send("config.propose_admin", config, instruction(config, "propose_admin", { admin: pq(alice), config: cfg }, { next: key(bob.address) }), [alice], "AdminProposed");
await refused("config.accept_admin by carol", config, instruction(config, "accept_admin", { pending: pq(carol), config: cfg }), [carol], "HasOne");
await send("config.accept_admin", config, instruction(config, "accept_admin", { pending: pq(bob), config: cfg }), [bob], "AdminChanged");
await refused("config.set_fee by the old admin", config, instruction(config, "set_fee", { admin: pq(alice), config: cfg }, { fee_bps: 5 }), [alice], "HasOne");
await send("config.set_fee", config, instruction(config, "set_fee", { admin: pq(bob), config: cfg }, { fee_bps: 5 }), [bob], "FeeSet");
assert.ok((await state(config, "Config", cfg)).admin.equals(key(bob.address)));

// ---------------------------------------------------------------------------------- report

mkdirSync(new URL("deployments/", root), { recursive: true });
const out = new URL(`deployments/edgenet-run-${run}.json`, root);
writeFileSync(out, JSON.stringify({ cluster: rpc.url, genesis, run, programs: Object.fromEntries(Object.entries(idls).map(([n, i]) => [n, i.address])), landed, refusals }, null, 2) + "\n");
console.log(`\nall passed: ${landed.length} transactions landed on edgenet (${landed.filter((l) => l.signer === "ml-dsa-44").length} ML-DSA-44-signed), ${refusals.length} refused as expected`);
console.log(`report: ${out.pathname}`);
