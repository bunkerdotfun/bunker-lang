/**
 * A client for programs compiled by bunkerc, driven by their idl.json: instructions (account
 * order, flags, proofs, data), PDAs from the IDL's seeds, state decoding and error names.
 *
 * - mainnet: a pq signer is { address: dev wallet, vector: its Vector account }; the Vector
 *   account goes right after the signer. Send the instruction through Vector (runAsDeployer in
 *   @bunker/core), which signs for the dev wallet after verifying the PQ signature.
 * - edgenet: a pq signer is { address: typed-signer address, proof: sha256(pk) ‖ bump }; the
 *   proofs go after the tag. Send it in a v2 transaction signed with ML-DSA-44.
 */
import { PublicKey, TransactionInstruction } from "@solana/web3.js";
import { sha256 } from "@noble/hashes/sha2";

export type Idl = any;
export type Arg = bigint | number | boolean | PublicKey;
export interface PqSigner {
  address: PublicKey;
  /** edgenet: sha256(ML-DSA-44 public key) ‖ bump (33 bytes). */
  proof?: Uint8Array;
  /** mainnet: the Bunker Vector account whose dev wallet `address` is. */
  vector?: PublicKey;
}
export type AccountArg = PublicKey | PqSigner;

const SIZES: Record<string, number> = { u8: 1, u16: 2, u32: 4, u64: 8, u128: 16, i64: 8, bool: 1, address: 32 };
const utf8 = (s: string) => new TextEncoder().encode(s);
const hex = (s: string) => Uint8Array.from(s.match(/../g) ?? [], (b) => parseInt(b, 16));
const toHex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const concat = (...xs: Uint8Array[]) => {
  const out = new Uint8Array(xs.reduce((n, x) => n + x.length, 0));
  let o = 0;
  for (const x of xs) out.set(x, (o += x.length) - x.length);
  return out;
};
const isPq = (a: AccountArg): a is PqSigner => !(a instanceof PublicKey);
const addr = (a: AccountArg) => (isPq(a) ? a.address : a);

/** A value as the program reads it: little-endian integers, 1-byte bools, 32-byte addresses. */
export function encode(type: string, v: Arg): Uint8Array {
  if (type === "address") return (v as PublicKey).toBytes();
  if (type === "bool") return Uint8Array.of(v ? 1 : 0);
  const n = SIZES[type];
  if (!n) throw new Error(`unknown type ${type}`);
  let x = BigInt(v as bigint | number);
  const bits = BigInt(n * 8);
  if (type === "i64") x = BigInt.asUintN(64, x);
  if (x < 0n || x >> bits) throw new Error(`${v} doesn't fit in ${type}`);
  const out = new Uint8Array(n);
  for (let i = 0; i < n; i++) out[i] = Number((x >> BigInt(8 * i)) & 0xffn);
  return out;
}

export function decode(type: string, d: Uint8Array, at: number): bigint | boolean | PublicKey {
  if (type === "address") return new PublicKey(d.slice(at, at + 32));
  if (type === "bool") return d[at] === 1;
  let x = 0n;
  for (let i = SIZES[type] - 1; i >= 0; i--) x = (x << 8n) | BigInt(d[at + i]);
  return type === "i64" ? BigInt.asIntN(64, x) : x;
}

/** findProgramAddress, synchronously. */
export function findPda(program: PublicKey, seeds: Uint8Array[]): [PublicKey, number] {
  for (let bump = 255; bump >= 0; bump--) {
    const h = sha256(concat(...seeds, Uint8Array.of(bump), program.toBytes(), utf8("ProgramDerivedAddress")));
    if (!PublicKey.isOnCurve(h)) return [new PublicKey(h), bump];
  }
  throw new Error("no PDA for these seeds");
}

export const programId = (idl: Idl) => new PublicKey(idl.address);

function ixDef(idl: Idl, name: string) {
  const def = idl.instructions.find((i: any) => i.name === name);
  if (!def) throw new Error(`${idl.name} has no instruction ${name}`);
  return def;
}

/**
 * The address of `account` in instruction `ix`, from its seeds. Account seeds come from
 * `accounts`, value seeds from `args` (only parameters can be derived here).
 */
export function pda(idl: Idl, ix: string, account: string, accounts: Record<string, AccountArg> = {}, args: Record<string, Arg> = {}): PublicKey {
  const def = ixDef(idl, ix);
  const a = def.accounts.find((x: any) => x.name === account);
  if (!a?.seeds) throw new Error(`${ix}.${account} has no seeds`);
  const seeds = a.seeds.map((s: any) => {
    if (s.kind === "bytes") return hex(s.hex);
    if (s.kind === "account") {
      const k = accounts[s.account];
      if (!k) throw new Error(`${ix}.${account}: seed account ${s.account} not given`);
      return addr(k).toBytes();
    }
    if (!(s.expr in args)) throw new Error(`${ix}.${account}: seed ${s.expr} must be given as an address`);
    return encode(s.type, args[s.expr]);
  });
  return findPda(programId(idl), seeds)[0];
}

/** The instruction `name`. Seeded accounts left out are derived; programs default to their address. */
export function instruction(idl: Idl, name: string, accounts: Record<string, AccountArg>, args: Record<string, Arg> = {}): TransactionInstruction {
  const def = ixDef(idl, name);
  const keys = def.accounts.map((a: any) => {
    let pubkey: PublicKey;
    if (a.kind === "pq_vector") {
      const s = accounts[a.for];
      if (!s || !isPq(s) || !s.vector) throw new Error(`${name}: ${a.for} needs its Vector account (mainnet)`);
      pubkey = s.vector;
    } else if (accounts[a.name]) {
      pubkey = addr(accounts[a.name]);
    } else if (a.kind === "program") {
      pubkey = new PublicKey(a.address);
    } else if (a.seeds) {
      pubkey = pda(idl, name, a.name, accounts, args);
    } else {
      throw new Error(`${name}: account ${a.name} not given`);
    }
    return { pubkey, isSigner: !!a.signer, isWritable: !!a.writable };
  });
  const parts: Uint8Array[] = [];
  for (const f of def.data) {
    if (f.name === "tag") parts.push(Uint8Array.of(f.value));
    else if (f.type === "pq_proof") {
      const s = accounts[f.for];
      if (!s || !isPq(s) || s.proof?.length !== 33) throw new Error(`${name}: ${f.for} needs its 33-byte proof (edgenet)`);
      parts.push(s.proof);
    } else {
      if (!(f.name in args)) throw new Error(`${name}: argument ${f.name} not given`);
      parts.push(encode(f.type, args[f.name]));
    }
  }
  return new TransactionInstruction({ programId: programId(idl), keys, data: concat(...parts) as any });
}

/** A state account's fields, after checking its discriminator and size. */
export function decodeState(idl: Idl, state: string, data: Uint8Array): Record<string, any> {
  const s = idl.states.find((x: any) => x.name === state);
  if (!s) throw new Error(`${idl.name} has no state ${state}`);
  if (data.length !== s.size || toHex(data.slice(0, 8)) !== s.discriminator) throw new Error(`not a ${state} account`);
  return Object.fromEntries(s.fields.map((f: any) => [f.name, decode(f.type, data, f.offset)]));
}

/** The name of a program error code (custom or built-in), if it is one of this program's. */
export function errorName(idl: Idl, code: number): string | undefined {
  return [...idl.errors, ...idl.builtin_errors].find((e: any) => e.code === code)?.name;
}

/** The error code a failed transaction's message carries ("custom program error: 0x..."). */
export function errorCode(err: unknown): number | undefined {
  const m = /custom program error: 0x([0-9a-f]+)/i.exec(String((err as any)?.message ?? err));
  return m ? parseInt(m[1], 16) : undefined;
}
