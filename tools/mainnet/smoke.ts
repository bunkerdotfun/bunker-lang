/**
 * After tools/deploy.sh mainnet: hello.say_hello signed by the admin vault's ML-DSA-44 key
 * (through Vector), and an ordinary Ed25519 wallet posing as a pq signer, which the program
 * refuses. A refused transaction fails the RPC's preflight, so it costs nothing.
 *
 *   tsx tools/mainnet/smoke.ts PAYER.json [rpc]
 */
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { Connection, Keypair, PublicKey } from "@solana/web3.js";
import { deployerState, fromHex, keygen, runAsDeployer, sendV1 } from "@bunker/core";
import { errorCode, errorName, instruction } from "../../clients/ts/bunkerlang.ts";

const [PAYER, RPC = "https://api.mainnet-beta.solana.com"] = process.argv.slice(2);
const root = new URL("../../", import.meta.url);
const connection = new Connection(RPC, "confirmed");
const payer = await Keypair.fromSecretKey(Uint8Array.from(JSON.parse(readFileSync(PAYER, "utf8"))));
const vault = JSON.parse(readFileSync(new URL("keys/mainnet/admin.mldsa44-vault.json", root), "utf8"));
const key = keygen("mldsa44", fromHex(vault.seed));
const st = await deployerState(connection, key);
assert.ok(st.ready);
const hello = JSON.parse(readFileSync(new URL("target/bunker/hello-mainnet/idl.json", root), "utf8"));
assert.equal(hello.target, "mainnet");

const ix = instruction(hello, "say_hello", { user: { address: st.system, vector: st.vector } });
const sent = await runAsDeployer(connection, payer, key, { instructions: [ix] });
const logged = (sent.logs ?? []).some((l) => l.includes("Hello from a post-quantum signer!"));
assert.ok(logged, "hello logged its greeting");
console.log(`hello.say_hello signed with ML-DSA-44 through Vector: ${sent.signature} (${sent.computeUnits} CU, ${sent.bytes} B)`);

let refusedWith = "";
try {
  await sendV1(connection, [instruction(hello, "say_hello", { user: { address: payer.publicKey, vector: st.vector } })], [payer]);
} catch (e) {
  refusedWith = errorName(hello, errorCode(e) ?? -1) ?? String(e);
}
assert.equal(refusedWith, "NotPqSigner");
console.log("an Ed25519 wallet as the pq signer: refused (NotPqSigner), at preflight");

mkdirSync(new URL("deployments/", root), { recursive: true });
writeFileSync(
  new URL("deployments/mainnet-smoke.json", root),
  JSON.stringify({ at: new Date().toISOString(), program: hello.address, signer: { scheme: "ml-dsa-44", vector: st.vector.toBase58(), dev_wallet: st.system.toBase58() }, signature: sent.signature, computeUnits: sent.computeUnits, bytes: sent.bytes, refused: { ed25519_as_pq_signer: "NotPqSigner" } }, null, 2) + "\n"
);
