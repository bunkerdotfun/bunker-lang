# BunkerLang

**A language for Solana programs where every authority is post-quantum.**

You write a `.bunker` file. `bunkerc` checks it and writes a readable
[Pinocchio](https://github.com/anza-xyz/pinocchio) Rust program. Solana's own toolchain
(`cargo build-sbf`) compiles that program into a deployable sBPF `.so`.

```
program counter

state Counter { owner: address  count: u64  bump: u8 }
error ZeroAmount

instruction add(amount: u64)
    owner:   pq signer
    counter: Counter mut seeds("counter", owner) has_one(owner)
{
    require amount > 0 else ZeroAmount
    counter.count += amount
}
```

## Live on Solana

The five [examplescode](examplescode/README.md) programs are deployed on both networks, built from
the same `.bunker` files. Each build is byte-identical to the one in
[deployments/](deployments/), and CI rebuilds them and compares the hashes.

| program | mainnet | edgenet |
|---|---|---|
| hello | [`BnkHubTv…KDS4`](https://solscan.io/account/BnkHubTviXP313NBdhRuV9KNwUMGbHNwf56LKZYnDKS4) | `BnkHubTviXP313NBdhRuV9KNwUMGbHNwf56LKZYnDKS4` |
| tipjar | [`BnkRiay1…KvB3`](https://solscan.io/account/BnkRiay13MKxbuCpeungrzzrCX3FS3gnpnHhbj67KvB3) | `BnkRiay13MKxbuCpeungrzzrCX3FS3gnpnHhbj67KvB3` |
| escrow | [`BnkGG11n…RAYG`](https://solscan.io/account/BnkGG11nrHy2B12wVQeFGZmcddsFvFravRCKQ1oiRAYG) | `BnkGG11nrHy2B12wVQeFGZmcddsFvFravRCKQ1oiRAYG` |
| poll | [`BnkNmYgs…5q4E`](https://solscan.io/account/BnkNmYgsU7DtGXLX5Yc4pmRBsqGLZt2cik7dcYUg5q4E) | `BnkNmYgsU7DtGXLX5Yc4pmRBsqGLZt2cik7dcYUg5q4E` |
| config | [`BnkoCSMs…YsEf`](https://solscan.io/account/BnkoCSMs88xMgAsSadGLLtuHpD9kVZ2GYzh2vAAHsYEf) | `BnkoCSMs88xMgAsSadGLLtuHpD9kVZ2GYzh2vAAHsYEf` |

**Who can upgrade them.** No Ed25519 key can:

- **Mainnet:** the dev wallet `GsasicMoBy6rM9scnTLLSiSSrgv6Jcg59hR7PfCmgfco` of a Bunker PQ
  vault with an ML-DSA-44 key. An upgrade has to be signed with that key and verified on chain
  through Vector.
- **Edgenet:** the ML-DSA-44 typed signer `HyCJ3NA8CjxqPRaZVPktxXaky2uYbnd3iJDkvkp9MHvN`.

**On mainnet,** `hello.say_hello` was signed with ML-DSA-44 through Vector:
[61kMJcJr…](https://solscan.io/tx/61kMJcJrTakNy83NtUqVcZC4ebFdL8nY6Hd97tKcKToUrAmuYdBHh2ktwiehKCmhteNNwZ8JbhvYatxZCHrg8wkA).
It cost 268,550 CU and took 2,837 bytes. An Ed25519 wallet that posed as the PQ signer was
refused with `NotPqSigner`. Record:
[deployments/mainnet-smoke.json](deployments/mainnet-smoke.json).

**On edgenet,** every flow of the five programs ran live with fresh ML-DSA-44 wallets in v2
transactions:

- 19 transactions landed, 18 of them ML-DSA-44-signed;
- 12 attempts were refused, as they should be;
- the transaction IDs are in [deployments/](deployments/).

Edgenet is a temporary cluster, and this one expires on 2026-12-24. When SIMD-0759 reaches
mainnet, the edgenet build is the one that goes to mainnet; see
[examplescode](examplescode/README.md#when-simd-0759-is-merged-into-mainnet).

## The rule

A program has two kinds of signer:

| kind | what it may do | Ed25519? |
|---|---|---|
| `pq signer` | authorize: own state, pass `has_one`, appear in seeds, be stored | no: must prove it's post-quantum |
| `fee_payer` | pay fees and rent, nothing else; its address can't even be read | allowed |

A plain `signer` is a compile error:

```
tests/bad/ed25519_admin.bunker:7:13: error: BunkerLang has no plain `signer`
  |
7 |     admin:  signer
  |             ^
  = help: write `pq signer` for an account that authorizes anything, or `fee_payer` for one that only pays fees and rent
```

So does any use of a fee payer's address: storing it, comparing it, seeding with it,
`has_one` on it, emitting it. An ordinary Ed25519 key can pay for an instruction, but it
can never become an authority over the program's state.

## One source, two targets

`pq signer` compiles to a different check on each network. The `.bunker` file stays the same.

| `--target` | `pq signer` is | how the program checks it |
|---|---|---|
| `edgenet` (default) | an ML-DSA-44 **typed signer** (SIMD-0759) | the signer passes a 33-byte proof, `sha256(pk) ‖ bump`, at the start of the data; the program re-derives `["typed-signer", 0x01, sha256(pk), bump]` under the System Program and compares |
| `mainnet` | the dev wallet of a **Bunker PQ vault** | the account after the signer is a Bunker Vector account (`Bnkv1…`) whose verifier is Falcon-512, ML-DSA-44 or XMSS; the signer must be its system PDA |

Both checks run from [runtime/bunker-rt](runtime/bunker-rt/src/pq.rs). The edgenet check
derives addresses exactly as Bunker's `bunker-pq` crate does, and is tested against the same
vectors. The mainnet check is the one from `bunker-qnft`.

## Also checked by default

- **Arithmetic** is checked: `+ - *` fail on overflow, `/ %` on zero. A cast that could lose
  bits is checked too.
- **State accounts** need the right owner, exact size and an 8-byte discriminator
  (`sha256("account:Name")[..8]`, as in Anchor). An account of another type can't stand in.
- **`init` creates only PDAs.** No keypair is needed, so no Ed25519 key is involved. A
  prefunded address is topped up, then allocated and assigned, so sending lamports to the
  address first can't block creation.
- **Instruction data** is read strictly: too short, too long or a bad bool fails.
- **No aliased state.** Two state accounts in one instruction, one of them written, must be
  different accounts. Otherwise each would be loaded separately and the last write would win:
  passing one counter as both sides of `give` would add to it from nothing.
- `pay(from, to, n)` keeps the source rent-exempt. `sol.transfer` refuses the same account
  on both sides.

## Install

Download `bunkerc` for Linux, macOS or Windows from the
[latest release](https://github.com/bunkerdotfun/bunker-lang/releases/latest). Check it with its `.sha256` file, then unpack it.

- **What the archive holds:** the `bunkerc` binary, the `bunker-rt` runtime it builds against,
  this README, [LANGUAGE.md](LANGUAGE.md) and the examples.
- **Building programs** also needs the Solana CLI, for `cargo build-sbf`.
- **The release also carries:**
  - the exact `.so` and IDL files deployed on mainnet and edgenet, with `SHA256SUMS`;
  - the VS Code extension (`bunkerlang-*.vsix`), with syntax highlighting and snippets. Install
    it with `code --install-extension bunkerlang-0.1.0.vsix`.

To build from source, run `cargo build --release`.

## Quick start

```sh
bunkerc check examples/vault.bunker
bunkerc build examples/vault.bunker --target edgenet
#  → target/bunker/vault-edgenet/{src/lib.rs, idl.json, deploy/vault.so}
bunkerc idl   examples/vault.bunker --target mainnet
```

`build` needs `cargo-build-sbf`, from the Solana CLI. It defaults to `--arch v3`; edgenet
only accepts sBPF v3. The program's address comes from `--id`, or from `id "..."` in the
file, or from `<name>-keypair.json` next to the file, which `solana-keygen` creates on the
first build. Keep that keypair: it is the program's address.

See [LANGUAGE.md](LANGUAGE.md) for the whole language.

## Examples

| file | shows |
|---|---|
| [counter.bunker](examples/counter.bunker) | `init` with seeds, `has_one`, events, errors, two state accounts |
| [vault.bunker](examples/vault.bunker) | a `fee_payer` sponsor, `sol.transfer`, `pay` |
| [vesting.bunker](examples/vesting.bunker) | functions, `clock`, `mul_div`, address seeds, early `return` |

[examplescode/](examplescode/README.md) has five basic Solana programs: hello, tip jar, escrow,
poll and config. Each comes in a mainnet version and an edgenet version, with a deploy script
and a mainnet rehearsal.

## Tests

`tools/test.sh` runs everything:

- **compiler**: 19 tests. Each post-quantum rule, types, literal ranges, `mut`, names,
  return paths, tags, seed order and warnings. Every example compiles for both targets.
- **runtime**: 4 tests, including the post-quantum test vectors.
- **VM**: 21 tests. Every example is built for its target and run in Mollusk (Agave's SVM).
  The examplescode programs run with the same test body on both targets.
  - Refused: Ed25519 signers with any proof, another wallet's proof, a flipped byte, a
    wrong bump, a missing signature.
  - Mainnet: lookalike Vector accounts, non-post-quantum verifiers, another vault's Vector
    account, unfinished keys.
  - Also covered: prefunded addresses, aliased state accounts, type confusion, wrong size
    and owner, overflow, strict data, `has_one`, and vesting across slots.

Measured in Mollusk: `counter.add` costs 3,786 CU on edgenet and about 3,870 CU on mainnet.
`vault.withdraw` costs 3,917 CU and `vesting.claim` 2,653 CU.

## Status: v0.1, experimental

What v0.1 is and isn't:

- **Not audited.** The five examplescode programs are live on mainnet and edgenet as examples.
  Don't trust real funds to them.
- **Where the programs have run:**
  - in Mollusk;
  - in a local mainnet rehearsal: mainnet's feature set, Bunker's Vector and verifiers cloned
    from mainnet, and real Falcon-512, ML-DSA-44 and XMSS vault signatures;
  - live on edgenet;
  - on mainnet: the PQ-signed hello above.

  See [examplescode/README.md](examplescode/README.md).
- **No token calls yet.** There is no Token-2022 or SPL Token CPI in the language, so
  BUNKERCURVE can't be written in it yet. That is the next milestone.
- **The guarantee is only as strong as what the check trusts:**
  - **Edgenet:** SIMD-0759 is still a proposal. If its seeds or scheme byte change,
    `bunker-rt/src/pq.rs` changes with them.
  - **Mainnet:** the check trusts Bunker's Vector deployer and its three verifiers. Today
    those are upgradeable by a single Ed25519 key. Until that authority moves to a multisig,
    and later becomes final, a mainnet program inherits that trust.
- **sBPF v3:** mainnet (Agave 4.5) and edgenet both accept sBPF v3, which `bunkerc` builds by
  default. For a cluster that doesn't, build with `--arch v0`.
- **Compiler trust:** the output is Rust, so rustc and LLVM produce the machine code. The
  BunkerLang compiler itself, the front end, is trusted to write the checks the source
  declares. Reviewing the generated `src/lib.rs` is how you confirm it did.

## Layout

```
crates/bunkerc/     the compiler: lexer, parser, check (the rules), codegen (Rust), idl
runtime/bunker-rt/  what generated programs link: PQ checks, state, PDAs, data, events
examples/           .bunker programs
examplescode/       basic Solana programs (hello, tipjar, escrow, poll, config) for both targets
clients/ts/         TypeScript client driven by a program's idl.json
tests/vm/           Mollusk tests of the compiled programs
tests/bad/          programs the compiler refuses, as documentation
tools/test.sh       build and test everything
tools/deploy.sh     deploy examplescode to edgenet or mainnet (dry run by default)
tools/mainnet-rehearsal/   local validator with mainnet's features + Bunker's Vector: deploy and run
tools/edgenet/      the same flows on edgenet with ML-DSA-44 v2 transactions
tools/mainnet/      the mainnet PQ vault (admin-vault.ts) and the post-deploy smoke test (smoke.ts)
deployments/        what is deployed where: addresses, build hashes, authorities, run records
editors/vscode/     VS Code extension: syntax highlighting and snippets for .bunker
```

The TypeScript client in `clients/ts` needs only `@solana/web3.js`. The scripts in `tools/`
also use `@bunker/core`, Bunker's SDK, for PQ vaults and edgenet v2 transactions.

## License

[Apache-2.0](LICENSE). To report a vulnerability, see [SECURITY.md](SECURITY.md). Changes are
listed in [CHANGELOG.md](CHANGELOG.md).

