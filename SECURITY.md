# Security

BunkerLang is young and **has not been audited**. Treat programs written in it, the deployed
examples included, as experimental: don't put more value in them than you can lose.

## What the language guarantees, and what it doesn't

- Every account that authorizes something is a `pq signer`. On `edgenet` that is an ML-DSA-44
  typed signer (SIMD-0759); the program re-derives its address from a proof. On `mainnet` it is
  the dev wallet of a Bunker PQ vault; the program checks the Vector account behind it.
- The `mainnet` target trusts Bunker's Vector program and its Falcon-512, ML-DSA-44 and XMSS
  verifiers: a flaw there, or a compromise of their upgrade authority, would reach every
  program built for that target.
- The compiler is trusted to emit the checks the source declares. Read the generated
  `src/lib.rs`: it is meant to be reviewed.
- An Ed25519 key that can upgrade a program can rewrite all of its checks. `tools/deploy.sh`
  hands the upgrade authority to a PQ wallet, or makes the program final.

## Reporting a vulnerability

Please report it privately through this repository's **Security → Report a vulnerability**
(GitHub private advisories), not in a public issue. Include the BunkerLang version, the
`.bunker` source and target, and how to reproduce it. We will acknowledge the report, and
credit you in the fix unless you'd rather we didn't.
