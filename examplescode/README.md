# examplescode: basic Solana programs in BunkerLang

Five small programs of the kind every Solana developer writes first. In each one, every authority
is post-quantum. Each `.bunker` file builds two versions: one for Solana mainnet today, and one for
Solana's post-quantum edgenet. The edgenet version is the one to put on mainnet once mainnet has
post-quantum signatures.

| program | what it does | shows |
|---|---|---|
| [hello.bunker](hello.bunker) | a post-quantum signer says hello: a log line and an event | the smallest program, events, `clock` |
| [tipjar.bunker](tipjar.bunker) | anyone tips from any wallet; only the PQ owner withdraws | `fee_payer` (an Ed25519 wallet that can only pay), `sol.transfer`, `pay` |
| [escrow.bunker](escrow.bunker) | the maker locks SOL for a taker until a deadline, then can take it back | parameter seeds, deadlines, `has_one` |
| [poll.bunker](poll.bunker) | yes/no votes, one per PQ voter | a ballot account per voter: a second vote fails because the ballot exists |
| [config.bunker](config.bunker) | settings with a capped fee, a pause switch and a two-step admin handover | the admin can only pass to a key that proves it is post-quantum |

## Two versions of each program

The source is the same for both. `--target` decides what a `pq signer` is.

| | `--target mainnet` | `--target edgenet` |
|---|---|---|
| a `pq signer` is | the dev wallet of a **Bunker PQ vault**: a Vector account holding a Falcon-512, ML-DSA-44 or XMSS key | an **ML-DSA-44 typed signer** (SIMD-0759) |
| a transaction is signed by | the PQ key, verified on chain by Bunker's verifier; Vector then signs for the dev wallet | the ML-DSA-44 key, verified by the validators themselves (v2 transaction) |
| runs on | Solana mainnet, today | Solana edgenet, today; mainnet once SIMD-0759 is live there |
| build | `bunkerc build examplescode/X.bunker --target mainnet` | `bunkerc build examplescode/X.bunker --target edgenet` |

Plain Ed25519 wallets can still pay fees and tip. They can never own, approve or withdraw
anything, on either version.

### When SIMD-0759 is merged into mainnet

Then the edgenet version runs on mainnet as is. The same `.bunker` files are built with
`--target edgenet` and deployed to mainnet as new programs. The vault versions stay up for
anyone already using them. Before that deploy:

- check that the final SIMD-0759 still derives addresses as
  `["typed-signer", 0x01, sha256(pk), bump]`. If it changed, update
  `runtime/bunker-rt/src/pq.rs`, rebuild, and rerun the tests;
- check that mainnet accepts transactions large enough for an ML-DSA-44 signer: 3,734 bytes
  per signer. Edgenet has v2 transactions of up to 8 KB, which needs SIMD-0742 on mainnet as
  well.

## What has been tested

**In Mollusk (Agave's VM), both versions:** `tests/vm/tests/examplescode.rs` runs every
program with the same test body for both targets: an ML-DSA-44 typed signer on edgenet, and an
ML-DSA-44 vault on mainnet. Each test checks the main flow, and that Ed25519 wallets posing as
PQ signers are refused. It also covers other signers, double votes, deadlines, fee caps and the
admin handover. Run `tools/test.sh`.

**Mainnet rehearsal: the mainnet version, as on mainnet, without spending anything.**
`tools/mainnet-rehearsal/run.sh` does the following:

- starts Agave 4.5 (mainnet runs 4.5.1) with **mainnet's feature set**;
- clones Bunker's **Vector program and its Falcon-512, ML-DSA-44 and XMSS verifiers from
  mainnet**;
- deploys the five programs with the ordinary `solana program deploy`, and compares each one
  on chain with its build;
- runs every flow with **real** PQ vaults.

Result of the run on 2026-12-20: 21 transactions landed and 12 attempts were refused.

- 19 of the landed transactions were PQ-signed: Falcon-512, ML-DSA-44 and XMSS.
- The 2 tips came from ordinary Ed25519 wallets.
- `hello`'s upgrade authority went to a Falcon-512 vault, and the program was upgraded with a
  PQ signature through Vector. The old Ed25519 deploy key was refused.

| refused attempt | error |
|---|---|
| an Ed25519 wallet acting as a pq signer, naming a real vault (hello, tipjar, poll) | `NotPqSigner` |
| a vault naming another vault's Vector account | `NotPqSigner` |
| withdrawing from someone else's jar | `WrongSeeds` |
| claiming an escrow twice, after its deadline, or refunding it before | `Settled`, `PastDeadline`, `BeforeDeadline` |
| voting twice | `AlreadyInitialized` |
| a fee above the cap, and the old admin after the handover | `FeeTooHigh`, `HasOne` |
| upgrading with the old Ed25519 key | `IncorrectAuthority` |

Cost per transaction, measured in that run:

- **Total compute:** 176–191k CU signed with Falcon-512, 268–272k with ML-DSA-44, and 44k with
  XMSS. Almost all of it is verifying the PQ signature.
- **The programs' own share:** about 2–8k CU, measured in Mollusk.
- **Transaction size:** about 1.1 KB with Falcon-512, 2.9 KB with ML-DSA-44, and 1.5 KB with XMSS.

**Edgenet, live, on 2026-12-20.** `tools/deploy.sh edgenet --yes` deployed the five programs.
Then `tools/edgenet/e2e.ts` ran the same flows with fresh ML-DSA-44 wallets in v2 transactions,
of about 3.9 KB each. The edgenet RPC keeps no logs, so the refusals were checked by simulation.

- **Landed:** 19 transactions. 18 were signed with ML-DSA-44 by the validators themselves; the
  other was a tip from an Ed25519 wallet.
- **Refused:** 12 attempts, the same cases as in the rehearsal.
- **Compute:** the programs' own share was 2–10k CU, because edgenet verifies the signature
  natively.
- **Record:** [deployments/edgenet-run-2026-12-20T18-00-54-721Z.json](../deployments/edgenet-run-2026-12-20T18-00-54-721Z.json).

**Mainnet, live, on 2026-12-20.** `tools/deploy.sh mainnet` deployed the five programs, and
[tools/mainnet/smoke.ts](../tools/mainnet/smoke.ts) then checked them:

- `hello.say_hello` was signed with ML-DSA-44 through Vector:
  [61kMJcJr…](https://solscan.io/tx/61kMJcJrTakNy83NtUqVcZC4ebFdL8nY6Hd97tKcKToUrAmuYdBHh2ktwiehKCmhteNNwZ8JbhvYatxZCHrg8wkA),
  using 268,550 CU;
- an Ed25519 wallet posing as the PQ signer was refused (`NotPqSigner`).

The rehearsal's full report is in
[deployments/rehearsal/](../deployments/rehearsal/mainnet-local-2026-12-20.json).

## Deploying

```sh
tools/test.sh                                   # build and test everything first
tools/deploy.sh edgenet                         # the plan and the cost (dry run)
tools/deploy.sh edgenet --yes                   # deploy; upgrade authority: an ML-DSA-44 admin
tools/deploy.sh mainnet --keypair PAYER.json --authority <PQ vault dev wallet>   # dry run
tools/deploy.sh mainnet --keypair PAYER.json --authority <PQ vault dev wallet> --yes
```

On mainnet on 2026-12-20, deploying all five cost **0.25 SOL**. Almost all of it is rent, which
comes back if the programs are closed. While each program's buffer is being written, the payer
needs a little more. The script makes the upgrade authority a PQ wallet (`--authority`), or no
one (`--final`). It won't leave the payer's Ed25519 key in charge. After deploying, it compares
each program on chain with its build, and records it in `deployments/<cluster>.json`.

The programs are live at the same `Bnk…` addresses on both networks:

| program | mainnet | edgenet |
|---|---|---|
| hello | [`BnkHubTviXP313NBdhRuV9KNwUMGbHNwf56LKZYnDKS4`](https://solscan.io/account/BnkHubTviXP313NBdhRuV9KNwUMGbHNwf56LKZYnDKS4) | live |
| tipjar | [`BnkRiay13MKxbuCpeungrzzrCX3FS3gnpnHhbj67KvB3`](https://solscan.io/account/BnkRiay13MKxbuCpeungrzzrCX3FS3gnpnHhbj67KvB3) | live |
| escrow | [`BnkGG11nrHy2B12wVQeFGZmcddsFvFravRCKQ1oiRAYG`](https://solscan.io/account/BnkGG11nrHy2B12wVQeFGZmcddsFvFravRCKQ1oiRAYG) | live |
| poll | [`BnkNmYgsU7DtGXLX5Yc4pmRBsqGLZt2cik7dcYUg5q4E`](https://solscan.io/account/BnkNmYgsU7DtGXLX5Yc4pmRBsqGLZt2cik7dcYUg5q4E) | live |
| config | [`BnkoCSMs88xMgAsSadGLLtuHpD9kVZ2GYzh2vAAHsYEf`](https://solscan.io/account/BnkoCSMs88xMgAsSadGLLtuHpD9kVZ2GYzh2vAAHsYEf) | live |

The upgrade authorities are post-quantum:

- **Mainnet:** the dev wallet `GsasicMoBy6rM9scnTLLSiSSrgv6Jcg59hR7PfCmgfco` of an ML-DSA-44
  Bunker vault.
- **Edgenet:** the ML-DSA-44 typed signer `HyCJ3NA8CjxqPRaZVPktxXaky2uYbnd3iJDkvkp9MHvN`.

The build hashes, slots and deploy signatures are in [deployments/](../deployments/). The
program keypair files are git-ignored. To deploy your own copies, remove the `id "…"` line
from each file. The first build then makes a new keypair, which gives the program a new address.

## Calling them from TypeScript

[clients/ts/bunkerlang.ts](../clients/ts/bunkerlang.ts) builds instructions from a program's
`idl.json` for either target. It gets the account order and flags right, adds each Vector
account on mainnet, and puts each proof in the data on edgenet. It also derives PDAs from the
IDL's seeds, decodes state accounts, and names errors. See
[tools/mainnet-rehearsal/e2e.ts](../tools/mainnet-rehearsal/e2e.ts) and
[tools/edgenet/e2e.ts](../tools/edgenet/e2e.ts).

```ts
const ix = instruction(idl, "withdraw", { owner: { address: devWallet, vector } }, { amount: 1_000_000 });
await runAsDeployer(connection, payer, pqKey, { instructions: [ix] });   // @bunker/core: signed through Vector
```

These are examples: none of them is audited.
