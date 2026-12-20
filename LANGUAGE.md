# BunkerLang v0.1 reference

A `.bunker` file is one Solana program. `bunkerc` checks the file against the rules below, then
writes a Pinocchio Rust crate, which `cargo build-sbf` turns into an sBPF `.so`. The README
covers why. This file covers what the language is.

- [A file](#a-file)
- [Lexical rules](#lexical-rules)
- [Items](#items)
- [Types](#types)
- [Accounts](#accounts)
- [What an instruction checks, in order](#what-an-instruction-checks-in-order)
- [Instruction data](#instruction-data)
- [Statements](#statements)
- [Expressions](#expressions)
- [Errors](#errors)
- [Targets](#targets)
- [Output: the crate and the IDL](#output-the-crate-and-the-idl)
- [Command line](#command-line)
- [Grammar](#grammar)
- [Not in v0.1](#not-in-v01)

## A file

```
/// Doc comments (///) attach to the next item, field or account and go into the IDL.
program vault                       // the first item, always; optionally: id "Base58..."

const MIN: u64 = 1_000              // constants
state Vault { owner: address  total: u64  bump: u8 }     // accounts this program owns
event Withdrawn { vault: address, amount: u64 }          // logged with sol_log_data
error NotEnough "The vault holds less than that"          // custom error codes

fn fee(x: u64) -> u64 { return x / 100 }                  // pure helper functions

instruction withdraw(amount: u64)   // name, optional @tag, optional parameters
    owner: pq signer                // the accounts, in on-chain order
    vault: Vault mut seeds("vault", owner) has_one(owner)
    to:    account mut
{                                   // the body
    require amount <= vault.total else NotEnough
    vault.total -= amount
    pay(vault, to, amount)
    emit Withdrawn { vault: vault.key, amount }
}
```

## Lexical rules

- **Whitespace and newlines don't matter.** `;` after a statement and `,` between fields,
  accounts or parameters can be left out.
- **Comments:** `//` runs to the end of the line. `///` is a doc comment: it attaches to the next
  item, field or account and goes into the IDL.
- **Numbers:** decimal (`1000`, `1_000`) or hex (`0xff`), up to 128 bits. There are no negative
  literals. `-x` negates an `i64` value.
- **Strings:** `"..."`, with the escapes `\n`, `\t`, `\"` and `\\`. Strings appear only as seeds,
  in `log(...)`, in error messages, and as base58 address constants.
- **Names** are letters, digits and `_`, and don't start with a digit. The following can't be
  used as names:
  - BunkerLang's own words: `program const state event error instruction fn let if else require
    fail emit return true false as pq signer fee_payer account clock sol pay log min max mul_div
    mul_div_up key lamports`;
  - Rust keywords, and the names the generated code uses (`ID`, `Error`, `Reader`, `Address`,
    `data`, `accounts`, ...);
  - names that start with `__` or `ix_`, or end in `_state`, `_bump`, `_proof`, `_vector`,
    `_seeds` or `_signer`.

  Accounts also can't be named `mut`, `init`, `seeds`, `has_one`, `payer` or `address`: those
  are modifier words. The compiler names the rule it applied.

## Items

The file starts with `program <name>`, optionally followed by `id "<base58 address>"`. After that,
items come in any order. Every top-level name must be unique.

### `const`

```
const MAX_DURATION: u64 = 80_000_000
const ENABLED: bool = true
const TREASURY: address = "Bnkv1vqjrLCdmNia6dnhTvr2zvGKNnx8uVTRRKpo9mBh"
```

The value must be a literal: a number that fits the type, `true`/`false`, or a base58 address
string.

### `state`

```
state Grant { creator: address  total: u64  bump: u8 }
```

A `state` type is an account owned by this program. Its layout:

| bytes | contents |
|---|---|
| 0–7 | discriminator: `sha256("account:Grant")[..8]`, the same as Anchor's |
| 8– | the fields in order, packed, little-endian, no padding |

`bool` takes 1 byte (0 or 1) and `address` 32. The account's size is exactly 8 plus the size of
its fields. A state account that is too short, too long, of another type or owned by another
program is refused.

A field named `bump` must be `u8`. `init` fills it with the PDA bump. After that, `seeds(...)`
checks use the stored bump, which is cheaper than searching for it.

### `event`

```
event Claimed { grant: address, amount: u64 }
```

`emit Claimed { ... }` logs one `sol_log_data` entry. The entry is
`sha256("event:Claimed")[..8]`, followed by the fields in the same packed layout as state.

### `error`

```
error NothingVested "Nothing to claim yet"
```

Codes start at 6000, in the order the errors are declared. The message is optional and goes into
the IDL.

### `fn`

```
fn vested(total: u64, start: u64, end: u64, now: u64) -> u64 {
    if now <= start { return 0 }
    if now >= end { return total }
    return mul_div(total, now - start, end - start)
}
```

Functions are pure. They see their parameters, constants and other functions. They can't touch
accounts, read `clock`, emit or move lamports. Every path must end in `return <value>` or
`fail <Error>`. Parameters can't be assigned.

### `instruction`

```
instruction create @3 (beneficiary: address, total: u64)
    creator: pq signer mut
    grant:   Grant init seeds("grant", creator, beneficiary) payer(creator)
    system:  program System
{ ... }
```

- **Tag:** the first byte of the instruction data. Without `@N`, instructions are numbered 0, 1,
  2, ... in file order, skipping any tag taken by an explicit `@N`. Tags are 0–255.
- **Parameters:** optional. They follow the proofs in the data, in order.
- **Accounts:** in on-chain order, before `{`. See [Accounts](#accounts). Clients may pass extra
  accounts after these; the program ignores them.
- **Body:** what runs after every account check has passed.

A program needs at least one instruction.

## Types

| type | size | notes |
|---|---|---|
| `u8` `u16` `u32` `u64` `u128` | 1 2 4 8 16 | unsigned |
| `i64` | 8 | the one signed type (`clock.unix_timestamp` is i64) |
| `bool` | 1 | |
| `address` | 32 | a public key or program address |

## Accounts

An account is declared as `name: kind modifiers`.

### Kinds

| kind | what it is | allowed modifiers |
|---|---|---|
| `pq signer` | a signer proven post-quantum (see [Targets](#targets)); may authorize | `mut` |
| `fee_payer` | a signer that only pays; may be an ordinary Ed25519 wallet; always writable | `mut` (implied) |
| `account` | any account; nothing about it is checked unless you say so | `mut`, `seeds`, `address` |
| `program System` | a program, checked by address. Also `Token`, `Token2022`, `AssociatedToken`, `Memo` | none |
| `<State>` | an account of one of this program's `state` types | `mut`, `init`, `seeds`, `has_one`, `payer` |

`signer` on its own is an error. Every signer is either a `pq signer` or a `fee_payer`.

**A fee payer's address can't be used anywhere.** Its `.key` can't be read, so it can't be
stored, compared, emitted or passed to a function. It also can't appear in `seeds(...)` or
`has_one(...)`. A fee payer may pay rent (`payer(...)`) and send lamports (`sol.transfer`), and
nothing else. This is what keeps an Ed25519 key from ever becoming an authority over the
program's state.

### Modifiers

| modifier | on | meaning |
|---|---|---|
| `mut` | any but programs | the account is writable; the program checks the writable flag. Needed to change state fields or move lamports |
| `init` | state | creates the account (implies `mut`). Needs `seeds(...)` and `payer(...)`; can't be combined with `has_one` |
| `seeds(p, ...)` | state, `account` | the account must be the program address derived from these seeds under this program |
| `has_one(f)` | state | the state's address field `f` must equal the address of this instruction's account named `f` |
| `payer(a)` | state with `init` | who pays the rent: a `pq signer mut` or a `fee_payer`. Needs `program System` among the accounts |
| `address(e)` | `account` | the account's address must equal `e`, an `address` value |

**Seeds** take 1 to 15 parts, each of which is one of:

- a string, as its bytes (at most 32);
- an account's name, which uses its address. It can't be the account itself or a fee payer;
- a value: a parameter, a constant, or a field of a state account declared **earlier** in the
  list. Integers are used as little-endian bytes at their width, `bool` as 1 byte, `address` as
  32 bytes.

**`init`** creates only program-derived addresses. No new keypair, and so no Ed25519 key, is
involved. The account must be the address its seeds derive (`WrongSeeds`), owned by the System
Program and empty (`AlreadyInitialized`). Lamports already there are fine: the payer tops the account up to rent exemption, then it is allocated and
assigned. Sending lamports to the address in advance can't block creation. The new state starts
zeroed, with `bump` filled in.

An `account` with `seeds(...)` is a PDA that this program can sign for. It may pay in
`sol.transfer`.

**Aliases:** if two state accounts of one instruction have the same address and either is
`mut`, the instruction fails with `SameAccount`. Each state account is loaded into its own copy
and written back at the end, so an alias would let the last write win. Passing one counter as
both sides of a transfer would then add to it from nothing.

### Reading accounts

| expression | type | for |
|---|---|---|
| `a.key` | `address` | any account but a `fee_payer` |
| `a.lamports` | `u64` | any account: its balance at that point in the body |
| `a.field` | the field's type | state accounts |

## What an instruction checks, in order

The generated program does this for every instruction, before the body:

1. **Data:** the tag, then the PQ proofs (edgenet), then the parameters. Too little or too much
   data is `BadData`. A `bool` that isn't 0 or 1 is also `BadData`.
2. **Signers, programs and writability**, account by account:
   - a `pq signer` must have signed (`NotSigner`) and be post-quantum (`NotPqSigner`);
   - a `fee_payer` must have signed;
   - a `program` must be at its address (`WrongAccount`);
   - an account that is `mut` must be writable (`NotWritable`).
3. **Aliases** between state accounts (`SameAccount`).
4. **Addresses, seeds and state**, in declaration order:
   - `address(...)`: `WrongAccount`;
   - each state account is loaded (`WrongOwner`, `WrongSize`, `WrongType`) or created (`init`);
   - `seeds(...)`: `WrongSeeds`;
   - `has_one(...)`: `HasOne`.
5. **The body.**
6. **Writable state accounts are written back.**

When any step fails, the whole transaction fails, and nothing it did stays.

## Instruction data

```
[tag: u8] [33-byte proof per pq signer, in account order — edgenet only] [parameters, in order]
```

Parameters use the same encoding as state fields: little-endian integers, 1-byte bools and
32-byte addresses. The IDL lists the exact layout of every instruction.

## Statements

| statement | |
|---|---|
| `let x = e` / `let x: T = e` | a local. Without a type, an untyped number is `u64` (`u128` if it doesn't fit) |
| `x = e`, `x += e`, `x -= e`, `x *= e` | locals and fields of `mut` state accounts. Parameters, `.key` and `.lamports` can't be assigned |
| `require c else E` | fail with error `E` unless `c` |
| `fail E` | fail with error `E` |
| `if c { } else if c { } else { }` | |
| `emit Ev { f: e, g }` | every field, once each; `g` alone means `g: g`. Instructions only |
| `sol.transfer(from, to, n)` | System Program transfer. `from` is a `pq signer`, a `fee_payer` or a seeded `account` (the program signs). Both accounts `mut`; needs `program System` |
| `pay(from, to, n)` | moves lamports out of a state account of this program. Both accounts `mut`. `from` keeps its rent-exempt minimum (`InsufficientFunds`); the same account on both sides is `SameAccount` |
| `log("text")` | a program log line |
| `return` | instructions: stop here, successfully; writable state is still written back |
| `return e` | functions: the result |

The compiler warns about a `sol.transfer` that comes after a `pay(...)`. On some clusters,
including edgenet, a call made after lamports moved directly can be refused
(`UnbalancedInstruction`), so do the transfer first.

Any other expression on a line of its own is an error: its value would go unused.

## Expressions

Precedence, from loosest to tightest binding:

| | |
|---|---|
| `\|\|` | bool |
| `&&` | bool |
| `==` `!=` `<` `<=` `>` `>=` | can't be chained; `<` and the others need numbers; `==`/`!=` work on any one type |
| `+` `-` | |
| `*` `/` `%` | |
| `!x` `-x` | `!` on bool; `-` on i64 only |
| `x as T` | between integer types |
| `a.b`, `f(...)` | fields, calls |

- **Arithmetic is checked.** Overflow and underflow fail with `Overflow`, and division or
  remainder by zero with `DivideByZero`. Both operands must be the same type; convert one with
  `as`.
- **Casts** that can't lose bits are free. A cast that might lose bits is checked at runtime
  (`Overflow`).
- **Untyped numbers** take the type they are used as, and must fit it. Arithmetic on two literals
  is folded at compile time, and an overflow there is a compile error.

### Built-ins

| | type | |
|---|---|---|
| `min(a, b)`, `max(a, b)` | the operands' | same integer type |
| `mul_div(a, b, c)` | `u64` | `a * b / c` through 128 bits, rounded down. `DivideByZero` if c = 0, `Overflow` if the result exceeds u64 |
| `mul_div_up(a, b, c)` | `u64` | the same, rounded up |
| `clock.slot`, `clock.epoch` | `u64` | instructions only; pass the value to functions |
| `clock.unix_timestamp` | `i64` | |

## Errors

Errors you declare are 6000, 6001, ..., in declaration order. Built-in errors:

| code | name | |
|---|---|---|
| 0xB000 (45056) | `NotPqSigner` | a `pq signer` isn't post-quantum, or its proof is wrong |
| 0xB001 | `NotSigner` | a signer didn't sign |
| 0xB002 | `NotWritable` | a `mut` account isn't writable |
| 0xB003 | `WrongAccount` | `address(...)` or `program ...` doesn't match |
| 0xB004 | `WrongOwner` | a state account isn't owned by this program |
| 0xB005 | `WrongSize` | a state account has the wrong size |
| 0xB006 | `WrongType` | a state account holds another type |
| 0xB007 | `WrongSeeds` | an account isn't the address its seeds derive |
| 0xB008 | `HasOne` | a `has_one` check failed |
| 0xB009 | `AlreadyInitialized` | an `init` account isn't an empty System account |
| 0xB00A | `Overflow` | arithmetic overflow, or a cast that doesn't fit |
| 0xB00B | `DivideByZero` | |
| 0xB00C | `BadData` | instruction data too short, too long or malformed |
| 0xB00D | `InsufficientFunds` | not enough lamports, or `pay` would leave the source below rent exemption |
| 0xB00E | `SameAccount` | one account given twice where two are needed |
| 0xB00F | `UnknownInstruction` | no instruction has this tag |

Too few accounts fails with Solana's `NotEnoughAccountKeys`.

## Targets

`--target` chooses what `pq signer` means. The source is the same for both.

### `edgenet` (default): SIMD-0759 typed signers

On the Solana edgenet cluster, a transaction can be signed with ML-DSA-44, and the signer's
address is

```
create_program_address(["typed-signer", [0x01], sha256(public_key), [bump]], System Program)
```

An Ed25519 key can't produce such an address, because it lies off the curve. A program, though,
only sees the address, not the key. So for each `pq signer` the client adds a 33-byte proof,
`sha256(public_key) ‖ bump`, to the instruction data. The program derives the address from the
proof and compares it with the signer's. The runtime has already checked the ML-DSA-44
signature itself.

### `mainnet`: Bunker PQ vault wallets

Solana mainnet has no post-quantum signatures. Instead, a `pq signer` is the dev wallet of a
Bunker Vector account (program `Bnkv1vqjrLCdmNia6dnhTvr2zvGKNnx8uVTRRKpo9mBh`). That wallet
signs only when the Vector program has verified a Falcon-512, ML-DSA-44 or XMSS signature. On
this target, the account **after** each `pq signer` named `x` is `x_vector`: the Vector account
it belongs to. The program checks that:

- `x` signed;
- `x_vector` is owned by the Vector program and is a full Vector account, not a nonce account;
- its nonce is set;
- its verifier is one of the three post-quantum verifiers;
- `x` is the program address `[x_vector, [bump]]` under the Vector program.

No proof bytes are added to the data on this target.

## Output: the crate and the IDL

`bunkerc emit` or `bunkerc build` writes `target/bunker/<name>-<target>/`:

- `Cargo.toml` and `src/lib.rs`: the program as readable Rust. It starts with a header naming
  the source file, and has one `ix_<name>` function per instruction. It depends on
  [runtime/bunker-rt](runtime/bunker-rt) and Pinocchio 0.12, with no allocator, and builds with
  overflow checks on.
- `idl.json`: the program's address and target. For every instruction it gives its accounts in
  on-chain order (including `x_vector` on mainnet), with signer and writable flags, seeds and
  payers, and its data layout (tag, proofs, parameters). It also lists every state and event
  with its discriminator and field offsets, and every error, built-in ones included.
- `deploy/<name>.so` after `build`.

## Command line

```
bunkerc check FILE.bunker [--target edgenet|mainnet]   check; print warnings
bunkerc emit  FILE.bunker [options]                    write the crate and idl.json
bunkerc build FILE.bunker [options]                    emit, then cargo build-sbf
bunkerc idl   FILE.bunker [--target ...]               print the IDL

--target edgenet|mainnet   default edgenet
--out DIR                  default target/bunker/<name>-<target>
--id ADDRESS               the program's address
--keypair FILE             default <name>-keypair.json next to the source
--arch v3|v0               sBPF version for build, default v3
--runtime DIR              the bunker-rt crate, default the one beside the compiler
```

The program's address is taken from the first of these that exists: `--id`, then `id "..."` in
the file, then the keypair file. `build` and `emit` create the keypair with `solana-keygen` if
it's missing. `idl` won't create one.

## Grammar

```
file        = doc* "program" IDENT ("id" STRING)? item*
item        = doc* (const | state | event | error | fn | instruction)
const       = "const" IDENT ":" type "=" literal
state       = "state" IDENT "{" (doc* IDENT ":" type ","?)* "}"
event       = "event" IDENT "{" (doc* IDENT ":" type ","?)* "}"
error       = "error" IDENT STRING?
fn          = "fn" IDENT params "->" type block
instruction = "instruction" IDENT ("@" INT)? params? account* block
params      = "(" (IDENT ":" type ("," IDENT ":" type)* ","?)? ")"
account     = doc* IDENT ":" kind modifier* ","?
kind        = "pq" "signer" | "fee_payer" | "account" | "program" IDENT | IDENT
modifier    = "mut" | "init" | "seeds" "(" expr ("," expr)* ")" | "has_one" "(" IDENT ")"
            | "payer" "(" IDENT ")" | "address" "(" expr ")"
block       = "{" (stmt ";"?)* "}"
stmt        = "let" IDENT (":" type)? "=" expr
            | expr ("=" | "+=" | "-=" | "*=") expr
            | "require" expr "else" IDENT
            | "fail" IDENT
            | if
            | "emit" IDENT "{" (IDENT (":" expr)? ","?)* "}"
            | "return" expr?
            | call                       (sol.transfer, pay or log)
if          = "if" expr block ("else" (if | block))?
expr        = or
or          = and ("||" and)*
and         = cmp ("&&" cmp)*
cmp         = add (("==" | "!=" | "<" | "<=" | ">" | ">=") add)?
add         = mul (("+" | "-") mul)*
mul         = unary (("*" | "/" | "%") unary)*
unary       = ("!" | "-") unary | postfix ("as" type)*
postfix     = primary ("." IDENT | "(" (expr ("," expr)*)? ")")*
primary     = INT | STRING | "true" | "false" | IDENT | "(" expr ")"
type        = "u8" | "u16" | "u32" | "u64" | "u128" | "i64" | "bool" | "address"
literal     = INT | "true" | "false" | STRING
doc         = "///" text to end of line
```

## Not in v0.1

These are left out on purpose for now, and are the next things to add:

- **Token CPIs** (SPL Token, Token-2022, associated token accounts). The `program Token...`
  kinds exist, but there are no calls to them yet. These are needed before BUNKERCURVE can be
  written in BunkerLang.
- **128-bit `mul_div`.** Today it takes and returns `u64`.
- **Closing accounts** and returning their rent. **Resizing** accounts.
- **Arrays, strings and nested structs** in state, events or parameters.
- **Loops.** Programs are straight-line, with `if`.
- **Calls to arbitrary programs.**
