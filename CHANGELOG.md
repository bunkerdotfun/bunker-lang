# Changelog

## v0.1.0 (2026-12-20)

The first release.

**Language and compiler**
- `bunkerc check | emit | build | idl`: `.bunker` source to a readable Pinocchio 0.12 crate, then
  `cargo build-sbf` to an sBPF v3 program, with a JSON IDL.
- Signers are `pq signer` or `fee_payer`; a plain `signer` is a compile error, and a fee payer's
  address can't be used anywhere.
- Two targets from one source: `edgenet` (SIMD-0759 ML-DSA-44 typed signers) and `mainnet`
  (dev wallets of Bunker PQ vaults: Falcon-512, ML-DSA-44 or XMSS through Vector).
- Checked arithmetic and casts, discriminated state accounts, PDA-only `init` that copes with
  prefunded addresses, strict instruction data, and no aliased writable state accounts.

**Runtime**: `bunker-rt`, the PQ signer checks and account, PDA, data and event helpers that
generated programs use, tested against the typed-signer vectors.

**Programs**
- `examples/`: counter, vault, vesting.
- `examplescode/`: hello, tipjar, escrow, poll, config, deployed on Solana edgenet and Solana
  mainnet (see `deployments/`).

**Tools**: an IDL-driven TypeScript client, `tools/deploy.sh`, the mainnet rehearsal (mainnet's
feature set with Bunker's Vector and verifiers), the edgenet run, and a VS Code extension.

**Tests**: 19 compiler, 4 runtime and 21 Mollusk VM tests; every examplescode program runs the
same tests on both targets.
