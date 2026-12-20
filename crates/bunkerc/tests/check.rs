//! What the checker refuses, and why. The post-quantum rules come first.

use bunkerc::ir::Target;

/// The error for `body`, put in a program with a state type, an event and an error.
fn refused(body: &str) -> String {
    let src = format!(
        "program t
         state Box {{ owner: address  n: u64  bump: u8 }}
         event Done {{ who: address  n: u64 }}
         error Nope \"no\"
         {body}"
    );
    match bunkerc::compile(&src, Target::Edgenet, None) {
        Ok(_) => panic!("accepted:\n{body}"),
        Err(d) => format!("{} {}", d.msg, d.help.unwrap_or_default()),
    }
}

fn accepted(body: &str) -> bunkerc::check::Checked {
    let src = format!(
        "program t
         state Box {{ owner: address  n: u64  bump: u8 }}
         event Done {{ who: address  n: u64 }}
         error Nope \"no\"
         {body}"
    );
    bunkerc::compile(&src, Target::Edgenet, None).unwrap_or_else(|d| panic!("{}: {:?}\n{body}", d.msg, d.help))
}

#[track_caller]
fn has(msg: &str, part: &str) {
    assert!(msg.contains(part), "expected `{part}` in: {msg}");
}

// ---------------------------------------------------------------- post-quantum rules

#[test]
fn a_plain_signer_is_refused() {
    let m = refused("instruction go  who: signer { }");
    has(&m, "no plain `signer`");
    has(&m, "pq signer");
}

#[test]
fn a_fee_payers_address_cant_be_read() {
    has(&refused("instruction go  p: fee_payer  b: Box mut { b.owner = p.key }"), "fee_payer: its address can't be used");
    has(&refused("instruction go  p: fee_payer { let k = p.key }"), "can't be used");
}

#[test]
fn a_fee_payer_cant_be_a_seed_or_an_owner() {
    has(&refused("instruction go  p: fee_payer  b: Box init seeds(\"b\", p) payer(p)  s: program System { }"), "fee_payer");
    has(&refused("instruction go  p: fee_payer  b: Box mut has_one(p) { }"), "has no field `p`");
    let src = "program t
        state Box { p: address  n: u64 }
        instruction go  p: fee_payer  b: Box mut has_one(p) { }";
    let d = bunkerc::compile(src, Target::Edgenet, None).unwrap_err();
    has(&d.msg, "fee_payer");
}

#[test]
fn a_fee_payer_can_pay() {
    accepted("instruction go  o: pq signer  p: fee_payer  b: Box init seeds(\"b\", o) payer(p)  s: program System { b.owner = o.key }");
    accepted("instruction go  o: pq signer  p: fee_payer  b: Box mut seeds(\"b\", o) has_one(owner)  owner: pq signer  s: program System {
        sol.transfer(p, b, 5)
    }");
}

#[test]
fn init_makes_only_program_addresses() {
    has(&refused("instruction go  o: pq signer mut  b: Box init payer(o)  s: program System { }"), "needs `seeds(...)`");
    has(&refused("instruction go  o: pq signer mut  b: Box init seeds(\"b\", o)  s: program System { }"), "who pays");
    has(&refused("instruction go  o: pq signer  b: Box init seeds(\"b\", o) payer(o)  s: program System { }"), "must be `mut`");
    has(&refused("instruction go  o: pq signer mut  b: Box init seeds(\"b\", o) payer(o) { }"), "System Program");
}

#[test]
fn pq_signers_take_no_seeds_or_addresses() {
    has(&refused("instruction go  o: pq signer seeds(\"x\") { }"), "a pq signer can't be `seeds`");
    has(&refused("instruction go  o: pq signer init { }"), "can't be `init`");
}

#[test]
fn only_pdas_and_signers_pay_by_transfer() {
    has(&refused("instruction go  o: pq signer  b: Box mut  s: program System { sol.transfer(b, o, 1) }"), "pay(b, o, amount)");
    has(&refused("instruction go  o: pq signer  x: account mut  s: program System { sol.transfer(x, o, 1) }"), "can't sign");
    has(&refused("instruction go  o: pq signer  x: account mut { sol.transfer(o, x, 1) }"), "System Program");
    has(&refused("instruction go  o: pq signer  x: account mut  s: program System { sol.transfer(o, x, 1) }"), "must be `mut`");
    accepted("instruction go  o: pq signer mut  x: account mut seeds(\"x\")  s: program System { sol.transfer(x, o, 1) }");
}

// ---------------------------------------------------------------- types and values

#[test]
fn types_must_match() {
    let m = refused("instruction go(a: u16, b: u64) { let c = a + b }");
    has(&m, "found u16 and u64");
    has(&m, "as");
    accepted("instruction go(a: u16, b: u64) { let c = a as u64 + b }");
    has(&refused("instruction go(a: u64) { let c: bool = a }"), "expected bool");
    has(&refused("instruction go(a: address) { let c = a + 1 }"), "expected address, found a number");
}

#[test]
fn numbers_must_fit() {
    has(&refused("instruction go { let x: u8 = 300 }"), "doesn't fit in u8");
    has(&refused("const BIG: u16 = 70000"), "doesn't fit");
    has(&refused("instruction go { let x = 0 - 1 }"), "overflows");
    accepted("instruction go { let x: u128 = 340282366920938463463374607431768211455 }");
}

#[test]
fn state_changes_need_mut() {
    has(&refused("instruction go  o: pq signer  b: Box { b.n = 1 }"), "read-only");
    has(&refused("instruction go  o: pq signer  b: Box mut { b.key = o.key }"), "can't change");
    has(&refused("instruction go(a: u64) { a = 2 }"), "parameter");
}

#[test]
fn names_resolve() {
    has(&refused("instruction go { require true else Missing }"), "unknown error `Missing`");
    has(&refused("instruction go { emit Done { n: 1 } }"), "needs `who`");
    has(&refused("instruction go  o: pq signer { let x = o }"), "o.key");
    has(&refused("instruction go  o: pq signer { let x = o.n }"), "not a state account");
    has(&refused("instruction go { let x = nothing }"), "unknown name");
    has(&refused("instruction go  b: Wallet { }"), "unknown account kind");
    has(&refused("instruction go  t: program Tokens { }"), "unknown program");
    has(&refused("instruction go(type: u64) { }"), "reserved");
    has(&refused("instruction go(b_state: u64) { }"), "generated code");
}

#[test]
fn functions_return_on_every_path() {
    has(&refused("fn f(a: u64) -> u64 { if a > 1 { return 1 } } instruction go { }"), "must end with `return`");
    accepted("fn f(a: u64) -> u64 { if a > 1 { return 1 } else { return 2 } } instruction go { let x = f(3) }");
    has(&refused("fn f(a: u64) -> u64 { return a } instruction go { f(3) }"), "isn't used");
}

#[test]
fn tags_are_unique() {
    has(&refused("instruction a @1 { } instruction b @1 { }"), "already");
    let c = accepted("instruction a @1 { } instruction b { } instruction c { }");
    let tags: Vec<u8> = c.program.instructions.iter().map(|i| i.tag).collect();
    assert_eq!(tags, vec![1, 0, 2]);
}

#[test]
fn seeds_read_only_earlier_state() {
    has(
        &refused("instruction go  o: pq signer  a: account seeds(\"a\", b.owner)  b: Box { }"),
        "isn't loaded yet",
    );
    accepted("instruction go  o: pq signer  b: Box  a: account seeds(\"a\", b.owner, b.n) { }");
}

#[test]
fn transfer_after_pay_warns() {
    let c = accepted(
        "instruction go  o: pq signer mut  b: Box mut  x: account mut seeds(\"x\")  s: program System {
            pay(b, o, 1)
            sol.transfer(x, o, 1)
        }",
    );
    assert_eq!(c.warnings.len(), 1);
    has(&c.warnings[0].msg, "after pay");
}

// ---------------------------------------------------------------- the examples and both targets

#[test]
fn the_examples_compile_for_both_targets() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.extension().map_or(true, |x| x != "bunker") {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        for t in [Target::Edgenet, Target::Mainnet] {
            let c = bunkerc::compile(&src, t, Some([7; 32])).unwrap_or_else(|d| panic!("{}: {}", path.display(), d.msg));
            assert!(c.warnings.is_empty(), "{}: {}", path.display(), c.warnings[0].msg);
            let rs = bunkerc::codegen::lib_rs(&c.program, "x.bunker");
            assert!(rs.contains("pub fn process_instruction"));
        }
        n += 1;
    }
    assert!(n >= 3);
}

#[test]
fn the_targets_differ_only_in_the_pq_check() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.bunker")).unwrap();
    let e = bunkerc::compile(&src, Target::Edgenet, Some([7; 32])).unwrap().program;
    let m = bunkerc::compile(&src, Target::Mainnet, Some([7; 32])).unwrap().program;
    let (re, rm) = (bunkerc::codegen::lib_rs(&e, "c"), bunkerc::codegen::lib_rs(&m, "c"));
    assert!(re.contains("bunker_rt::pq::typed_signer(owner, owner_proof)?;"));
    assert!(rm.contains("bunker_rt::pq::vault_signer(owner, owner_vector)?;"));
    assert!(!rm.contains("typed_signer") && !re.contains("vault_signer"));
    let (ie, im) = (bunkerc::idl::idl(&e), bunkerc::idl::idl(&m));
    let add_e = &ie["instructions"][1];
    let add_m = &im["instructions"][1];
    assert_eq!(add_e["data"][1]["type"], "pq_proof");
    assert_eq!(add_m["data"][1]["name"], "amount");
    assert_eq!(add_m["accounts"][1]["kind"], "pq_vector");
    assert_eq!(add_e["accounts"].as_array().unwrap().len() + 1, add_m["accounts"].as_array().unwrap().len());
}

#[test]
fn errors_point_at_the_line() {
    let src = "program t\n\ninstruction go\n    who: signer\n{ }\n";
    let d = bunkerc::compile(src, Target::Edgenet, None).unwrap_err();
    assert_eq!((d.span.line, d.span.col), (4, 10));
    let shown = d.render("error", "t.bunker", src);
    has(&shown, "t.bunker:4:10: error:");
    has(&shown, "who: signer");
}
