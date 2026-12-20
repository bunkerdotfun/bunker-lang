//! The interface, as JSON: what a client needs to build instructions and read state and events.

use crate::b58;
use crate::ir::*;
use serde_json::{json, Value};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn fields(fs: &[FieldDef]) -> Value {
    Value::Array(fs.iter().map(|f| json!({ "name": f.name, "type": f.ty.name(), "offset": f.offset, "docs": f.docs })).collect())
}

pub const BUILTIN_ERRORS: [(&str, &str); 16] = [
    ("NotPqSigner", "A pq signer is not post-quantum, or its proof is wrong"),
    ("NotSigner", "A signer account did not sign"),
    ("NotWritable", "An account that is written to is not writable"),
    ("WrongAccount", "An account is not the one the instruction expects"),
    ("WrongOwner", "A state account is not owned by this program"),
    ("WrongSize", "A state account has the wrong size"),
    ("WrongType", "A state account holds another type"),
    ("WrongSeeds", "An account is not the program address its seeds derive"),
    ("HasOne", "A has_one check failed"),
    ("AlreadyInitialized", "An init account already exists"),
    ("Overflow", "Arithmetic overflowed, or a cast didn't fit"),
    ("DivideByZero", "Division by zero"),
    ("BadData", "Instruction or account data is malformed"),
    ("InsufficientFunds", "Not enough lamports, or the account would lose rent exemption"),
    ("SameAccount", "The same account was given twice where two are needed"),
    ("UnknownInstruction", "The instruction tag is unknown"),
];

pub fn idl(p: &Program) -> Value {
    let instructions: Vec<Value> = p
        .instructions
        .iter()
        .map(|i| {
            let mut accounts = Vec::new();
            for a in &i.accounts {
                let (kind, extra) = match a.kind {
                    AcctKind::PqSigner => ("pq_signer", json!({})),
                    AcctKind::FeePayer => ("fee_payer", json!({})),
                    AcctKind::Any => ("account", json!({})),
                    AcctKind::Program(pn) => ("program", json!({ "program": pn.name(), "address": pn.address() })),
                    AcctKind::State(si) => ("state", json!({ "state": p.states[si].name })),
                };
                let seeds = a.seeds.as_ref().map(|ss| {
                    ss.iter()
                        .map(|s| match s {
                            SeedPart::Bytes(b) => json!({ "kind": "bytes", "hex": hex(b), "utf8": String::from_utf8_lossy(b) }),
                            SeedPart::Key(k) => json!({ "kind": "account", "account": k }),
                            SeedPart::Value(e) => json!({ "kind": "value", "type": e.ty.name(), "expr": crate::codegen::ex(e) }),
                        })
                        .collect::<Vec<_>>()
                });
                let mut v = json!({
                    "name": a.name,
                    "kind": kind,
                    "signer": a.signs(),
                    "writable": a.writable,
                    "init": a.init,
                    "docs": a.docs,
                });
                if let Value::Object(m) = extra {
                    v.as_object_mut().unwrap().extend(m);
                }
                if let Some(s) = seeds {
                    v["seeds"] = Value::Array(s);
                }
                if !a.has_one.is_empty() {
                    v["has_one"] = json!(a.has_one);
                }
                if let Some(pay) = &a.payer {
                    v["payer"] = json!(pay);
                }
                accounts.push(v);
                if a.kind == AcctKind::PqSigner && p.target == Target::Mainnet {
                    accounts.push(json!({
                        "name": format!("{}_vector", a.name),
                        "kind": "pq_vector",
                        "for": a.name,
                        "signer": false,
                        "writable": false,
                        "docs": [format!("The Bunker Vector account whose dev wallet is `{}`.", a.name)],
                    }));
                }
            }
            let mut data = vec![json!({ "name": "tag", "type": "u8", "value": i.tag })];
            if p.target == Target::Edgenet {
                for a in i.pq_signers() {
                    data.push(json!({ "name": format!("{}_proof", a.name), "type": "pq_proof", "size": 33, "for": a.name,
                        "docs": ["sha256(ML-DSA-44 public key) ‖ bump of the signer's SIMD-0759 typed-signer address"] }));
                }
            }
            for (n, t) in &i.params {
                data.push(json!({ "name": n, "type": t.name(), "size": t.size() }));
            }
            json!({ "name": i.name, "tag": i.tag, "docs": i.docs, "accounts": accounts, "data": data })
        })
        .collect();
    json!({
        "bunkerc": crate::codegen::VERSION,
        "name": p.name,
        "address": b58::encode(&p.id),
        "target": p.target.name(),
        "pq_signer": match p.target {
            Target::Edgenet => "SIMD-0759 ML-DSA-44 typed signer; 33-byte proof per pq signer at the start of the data, in account order",
            Target::Mainnet => "dev wallet of a Bunker PQ vault (Vector Bnkv1vqjrLCdmNia6dnhTvr2zvGKNnx8uVTRRKpo9mBh, verifier Falcon-512, ML-DSA-44 or XMSS); its Vector account follows it",
        },
        "docs": p.docs,
        "instructions": instructions,
        "states": p.states.iter().map(|s| json!({
            "name": s.name, "discriminator": hex(&s.discriminator), "size": s.len, "docs": s.docs, "fields": fields(&s.fields)
        })).collect::<Vec<_>>(),
        "events": p.events.iter().map(|e| json!({
            "name": e.name, "discriminator": hex(&e.discriminator), "size": e.len, "docs": e.docs, "fields": fields(&e.fields)
        })).collect::<Vec<_>>(),
        "errors": p.errors.iter().map(|e| json!({ "code": e.code, "name": e.name, "msg": e.message, "docs": e.docs })).collect::<Vec<_>>(),
        "builtin_errors": BUILTIN_ERRORS.iter().enumerate().map(|(k, (n, m))| json!({ "code": 0xB000 + k as u32, "name": n, "msg": m })).collect::<Vec<_>>(),
        "constants": p.consts.iter().map(|c| json!({ "name": c.name, "type": c.ty.name(), "value": match &c.value {
            Lit::Int(v) => json!(v.to_string()), Lit::Bool(b) => json!(b), Lit::Address(a) => json!(b58::encode(a)),
        }})).collect::<Vec<_>>(),
    })
}
