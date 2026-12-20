/**
 * The upgrade authority of the mainnet examplescode programs: an ML-DSA-44 Bunker PQ vault.
 * Creates it on first run (its Vector account holds the public key; rent ~0.011 SOL), then
 * prints its dev wallet, the address deploy.sh --authority takes.
 *
 *   tsx tools/mainnet/admin-vault.ts PAYER.json [rpc]
 *
 * The key's seed is kept in keys/mainnet/admin.mldsa44-vault.json (mode 600). Back it up: it is
 * the only way to upgrade the programs.
 */
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { Connection, Keypair } from "@solana/web3.js";
import { createDeployer, deployerState, deriveBrowserSeed, fromHex, keygen, toHex } from "@bunker/core";

const [PAYER, RPC = "https://api.mainnet-beta.solana.com"] = process.argv.slice(2);
if (!PAYER) throw new Error("usage: admin-vault.ts PAYER.json [rpc]");
const file = new URL("../../keys/mainnet/admin.mldsa44-vault.json", import.meta.url);
const connection = new Connection(RPC, "confirmed");

let seed: Uint8Array;
if (existsSync(file)) seed = fromHex(JSON.parse(readFileSync(file, "utf8")).seed);
else {
  seed = deriveBrowserSeed({ scheme: "mldsa44", context: "bunkerlang mainnet upgrade authority" });
  mkdirSync(new URL(".", file), { recursive: true, mode: 0o700 });
  writeFileSync(file, JSON.stringify({ scheme: "mldsa44", seed: toHex(seed), created: new Date().toISOString() }, null, 2) + "\n", { mode: 0o600 });
}
chmodSync(file, 0o600);
const key = keygen("mldsa44", seed);
let st = await deployerState(connection, key);
if (!st.ready) {
  const payer = await Keypair.fromSecretKey(Uint8Array.from(JSON.parse(readFileSync(PAYER, "utf8"))));
  const sent = await createDeployer(connection, payer, key);
  for (const s of sent) console.error(`vault tx ${s.signature}`);
  st = await deployerState(connection, key);
  if (!st.ready) throw new Error("the vault isn't ready after creation");
}
const j = JSON.parse(readFileSync(file, "utf8"));
writeFileSync(file, JSON.stringify({ ...j, vector: st.vector.toBase58(), dev_wallet: st.system.toBase58(), verifier: st.verifier?.toBase58() }, null, 2) + "\n", { mode: 0o600 });
console.error(`vector ${st.vector.toBase58()}, verifier ${st.verifier?.toBase58()}`);
console.log(st.system.toBase58());
