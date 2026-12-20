//! The example programs, as `bunkerc build` compiled them (target/bunker/<name>-<target>), run in
//! Mollusk. Mollusk takes each account's signer flag from the instruction, without signatures, so
//! these tests check what a program does with a signer: whether it accepts it as post-quantum.
//!
//! Run tools/test.sh, which builds the programs first.

use bunkerlang_vm_tests::*;

// ------------------------------------------------------------------------------------- counter

fn counter_open(p: &Prog, owner: &Pq, counter: Address, counter_acct: Account) -> mollusk_svm::result::InstructionResult {
    Ix::new(0).pq(owner, true, true, 10 * SOL).acct(counter, counter_acct, true, false).system().run(p)
}

fn counter_add(p: &Prog, owner: &Pq, counter: (Address, Account), amount: u64) -> mollusk_svm::result::InstructionResult {
    Ix::new(1).pq(owner, false, true, SOL).acct(counter.0, counter.1, true, false).arg(&amount.to_le_bytes()).run(p)
}

/// Opens `owner`'s counter and returns it.
fn opened_counter(p: &Prog, owner: &Pq) -> (Address, Account) {
    let c = pda(p, &[b"counter", owner.address.as_ref()]);
    let r = counter_open(p, owner, c, empty());
    ok(&r);
    (c, account(&r, &c).clone())
}

#[test]
fn counter_edgenet_open_and_add() {
    let p = load("counter", "edgenet");
    let a = typed(1);
    let (c, acct) = opened_counter(&p, &a);
    assert_eq!(acct.owner, p.id);
    assert_eq!(acct.data.len(), 49);
    assert_eq!(hex(&acct.data[..8]), p.idl["states"][0]["discriminator"].as_str().unwrap());
    assert_eq!(&acct.data[8..40], a.address.as_ref());
    assert_eq!(acct.lamports, p.vm.sysvars.rent.minimum_balance(49));
    let r = counter_add(&p, &a, (c, acct), 5);
    ok(&r);
    let r = counter_add(&p, &a, (c, account(&r, &c).clone()), 7);
    ok(&r);
    let d = &account(&r, &c).data;
    assert_eq!(u64_at(d, 40), 12);
    println!("counter add: {} CU", r.compute_units_consumed);
}

#[test]
fn counter_edgenet_refuses_ed25519_signers() {
    let p = load("counter", "edgenet");
    let key = ed25519(1);
    // An ordinary wallet, with any proof: no typed-signer proof derives an on-curve address.
    for proof in [typed(1).proof, typed(2).proof, vec![0; 33]] {
        let s = Pq { address: key, proof, vector: None };
        let c = pda(&p, &[b"counter", key.as_ref()]);
        fails(&counter_open(&p, &s, c, empty()), NOT_PQ_SIGNER);
    }
}

#[test]
fn counter_edgenet_refuses_wrong_proofs() {
    let p = load("counter", "edgenet");
    let (a, b) = (typed(1), typed(2));
    let c = pda(&p, &[b"counter", a.address.as_ref()]);
    let stolen = Pq { address: a.address, proof: b.proof.clone(), vector: None };
    fails(&counter_open(&p, &stolen, c, empty()), NOT_PQ_SIGNER);
    let mut bent = a.clone();
    bent.proof[3] ^= 1;
    fails(&counter_open(&p, &bent, c, empty()), NOT_PQ_SIGNER);
    let mut bump = a.clone();
    bump.proof[32] = bump.proof[32].wrapping_sub(1);
    fails(&counter_open(&p, &bump, c, empty()), NOT_PQ_SIGNER);
}

#[test]
fn counter_edgenet_needs_the_signature() {
    let p = load("counter", "edgenet");
    let a = typed(1);
    let c = pda(&p, &[b"counter", a.address.as_ref()]);
    let r = Ix::new(0).pq(&a, true, false, SOL).acct(c, empty(), true, false).system().run(&p);
    fails(&r, NOT_SIGNER);
}

#[test]
fn counter_edgenet_only_the_owner_adds() {
    let p = load("counter", "edgenet");
    let (a, b) = (typed(1), typed(2));
    let counter = opened_counter(&p, &a);
    // b's seeds derive b's counter, not a's.
    fails(&counter_add(&p, &b, counter, 1), WRONG_SEEDS);
}

#[test]
fn counter_edgenet_checks_amounts() {
    let p = load("counter", "edgenet");
    let a = typed(1);
    let (c, acct) = opened_counter(&p, &a);
    fails(&counter_add(&p, &a, (c, acct.clone()), 0), 6000);
    let r = counter_add(&p, &a, (c, acct), u64::MAX);
    ok(&r);
    fails(&counter_add(&p, &a, (c, account(&r, &c).clone()), 1), OVERFLOW);
}

#[test]
fn counter_edgenet_opens_a_prefunded_address() {
    // Anyone can send lamports to the counter's address first; a plain CreateAccount would fail.
    let p = load("counter", "edgenet");
    let a = typed(1);
    let c = pda(&p, &[b"counter", a.address.as_ref()]);
    for pre in [1, 890_880, 10 * SOL] {
        let r = counter_open(&p, &a, c, wallet(pre));
        ok(&r);
        let acct = account(&r, &c);
        assert_eq!(acct.owner, p.id);
        assert_eq!(acct.lamports, pre.max(p.vm.sysvars.rent.minimum_balance(49)));
    }
    // An address that already holds data is refused.
    let (c2, opened) = opened_counter(&p, &a);
    assert_eq!(c2, c);
    let r = counter_open(&p, &a, c, opened);
    assert!(!matches!(r.program_result, ProgramResult::Success));
}

#[test]
fn counter_edgenet_checks_state_accounts() {
    let p = load("counter", "edgenet");
    let a = typed(1);
    let (c, acct) = opened_counter(&p, &a);
    let mut other_type = acct.clone();
    other_type.data[0] ^= 0xff;
    fails(&counter_add(&p, &a, (c, other_type), 1), WRONG_TYPE);
    let mut longer = acct.clone();
    longer.data.push(0);
    fails(&counter_add(&p, &a, (c, longer), 1), WRONG_SIZE);
    let mut foreign = acct.clone();
    foreign.owner = SYSTEM;
    fails(&counter_add(&p, &a, (c, foreign), 1), WRONG_OWNER);
}

#[test]
fn counter_edgenet_give_moves_count() {
    let p = load("counter", "edgenet");
    let (a, b) = (typed(1), typed(2));
    let (ca, acct_a) = opened_counter(&p, &a);
    let (cb, acct_b) = opened_counter(&p, &b);
    let acct_a = account(&counter_add(&p, &a, (ca, acct_a), 10), &ca).clone();
    let give = |from: (Address, Account), to: (Address, Account), amount: u64| {
        Ix::new(2).pq(&a, false, true, SOL).acct(from.0, from.1, true, false).acct(to.0, to.1, true, false).arg(&amount.to_le_bytes()).run(&p)
    };
    let r = give((ca, acct_a.clone()), (cb, acct_b.clone()), 4);
    ok(&r);
    assert_eq!(u64_at(&account(&r, &ca).data, 40), 6);
    assert_eq!(u64_at(&account(&r, &cb).data, 40), 4);
    fails(&give((ca, acct_a.clone()), (cb, acct_b), 11), OVERFLOW);
    // The same counter on both sides: each side would load its own copy and the last store would
    // win, adding `amount` from nothing. It must be refused.
    let r = give((ca, acct_a.clone()), (ca, acct_a), 4);
    if matches!(r.program_result, ProgramResult::Success) {
        panic!("aliased give succeeded: count is now {}", u64_at(&account(&r, &ca).data, 40));
    }
    fails(&r, SAME_ACCOUNT);
}

#[test]
fn counter_edgenet_reads_data_strictly() {
    let p = load("counter", "edgenet");
    let a = typed(1);
    let (c, acct) = opened_counter(&p, &a);
    let r = Ix::new(1).pq(&a, false, true, SOL).acct(c, acct.clone(), true, false).arg(&5u64.to_le_bytes()).arg(&[0]).run(&p);
    fails(&r, BAD_DATA);
    let r = Ix::new(1).pq(&a, false, true, SOL).acct(c, acct.clone(), true, false).arg(&[5, 0, 0]).run(&p);
    fails(&r, BAD_DATA);
    let r = Ix::new(9).pq(&a, false, true, SOL).acct(c, acct, true, false).run(&p);
    fails(&r, UNKNOWN_INSTRUCTION);
}

#[test]
fn counter_mainnet_accepts_pq_vault_wallets() {
    let p = load("counter", "mainnet");
    for (seed, verifier) in [(1, FALCON), (2, MLDSA)] {
        let w = vault_wallet(seed, verifier, VECTOR);
        let (c, acct) = opened_counter(&p, &w);
        assert_eq!(&acct.data[8..40], w.address.as_ref());
        let r = counter_add(&p, &w, (c, acct), 3);
        ok(&r);
        println!("counter add (mainnet, {verifier}): {} CU", r.compute_units_consumed);
    }
}

#[test]
fn counter_mainnet_refuses_other_signers() {
    let p = load("counter", "mainnet");
    let open = |s: &Pq| {
        let c = pda(&p, &[b"counter", s.address.as_ref()]);
        counter_open(&p, s, c, empty())
    };
    // A verifier that isn't one of Bunker's post-quantum ones (e.g. an Ed25519 verifier).
    fails(&open(&vault_wallet(1, "Ed25519SigVerify111111111111111111111111111", VECTOR)), NOT_PQ_SIGNER);
    // A look-alike Vector account owned by another program.
    fails(&open(&vault_wallet(1, FALCON, "BPFLoaderUpgradeab1e11111111111111111111111")), NOT_PQ_SIGNER);
    // The wallet of one vault with another vault's Vector account.
    let (w1, w2) = (vault_wallet(1, FALCON, VECTOR), vault_wallet(2, FALCON, VECTOR));
    fails(&open(&Pq { address: w1.address, proof: vec![], vector: w2.vector.clone() }), NOT_PQ_SIGNER);
    // A Vector account whose key isn't all written yet (zero nonce).
    let mut unfinished = vault_wallet(3, FALCON, VECTOR);
    unfinished.vector.as_mut().unwrap().1.data[..32].fill(0);
    fails(&open(&unfinished), NOT_PQ_SIGNER);
    // An ordinary wallet, with any Vector account next to it.
    fails(&open(&Pq { address: ed25519(1), proof: vec![], vector: w1.vector.clone() }), NOT_PQ_SIGNER);
    // Not signed.
    let c = pda(&p, &[b"counter", w1.address.as_ref()]);
    fails(&Ix::new(0).pq(&w1, true, false, SOL).acct(c, empty(), true, false).system().run(&p), NOT_SIGNER);
}

// --------------------------------------------------------------------------------------- vault

fn vault_open(p: &Prog, owner: &Pq, sponsor: Address) -> (Address, Account) {
    let v = pda(p, &[b"vault", owner.address.as_ref()]);
    let r = Ix::new(0)
        .pq(owner, false, true, 0)
        .acct(sponsor, wallet(SOL), true, true)
        .acct(v, empty(), true, false)
        .system()
        .run(p);
    ok(&r);
    (v, account(&r, &v).clone())
}

#[test]
fn vault_edgenet_sponsor_opens_owner_withdraws() {
    let p = load("vault", "edgenet");
    let a = typed(1);
    // The sponsor is an ordinary Ed25519 wallet: allowed to pay, nothing more.
    let sponsor = ed25519(9);
    let (v, acct) = vault_open(&p, &a, sponsor);
    assert_eq!(&acct.data[8..40], a.address.as_ref());
    let rent = acct.lamports;

    let r = Ix::new(1)
        .pq(&a, true, true, 5 * SOL)
        .acct(v, acct, true, false)
        .system()
        .arg(&(2 * SOL).to_le_bytes())
        .run(&p);
    ok(&r);
    let acct = account(&r, &v).clone();
    assert_eq!(acct.lamports, rent + 2 * SOL);
    assert_eq!(account(&r, &a.address).lamports, 3 * SOL);
    assert_eq!(u64_at(&acct.data, 40), 2 * SOL);

    let to = ed25519(3);
    let r = Ix::new(2)
        .pq(&a, false, true, 0)
        .acct(v, acct.clone(), true, false)
        .acct(to, wallet(0), true, false)
        .arg(&(SOL / 2).to_le_bytes())
        .run(&p);
    ok(&r);
    assert_eq!(account(&r, &to).lamports, SOL / 2);
    assert_eq!(u64_at(&account(&r, &v).data, 40), 3 * SOL / 2);
    println!("vault withdraw: {} CU", r.compute_units_consumed);

    // More than it holds.
    let r = Ix::new(2)
        .pq(&a, false, true, 0)
        .acct(v, acct.clone(), true, false)
        .acct(to, wallet(0), true, false)
        .arg(&(3 * SOL).to_le_bytes())
        .run(&p);
    fails(&r, 6001);
    // Another post-quantum wallet can't withdraw it.
    let b = typed(2);
    let r = Ix::new(2)
        .pq(&b, false, true, 0)
        .acct(v, acct, true, false)
        .acct(to, wallet(0), true, false)
        .arg(&1u64.to_le_bytes())
        .run(&p);
    fails(&r, WRONG_SEEDS);
}

#[test]
fn vault_edgenet_sponsor_must_sign() {
    let p = load("vault", "edgenet");
    let a = typed(1);
    let v = pda(&p, &[b"vault", a.address.as_ref()]);
    let r = Ix::new(0)
        .pq(&a, false, true, 0)
        .acct(ed25519(9), wallet(SOL), true, false)
        .acct(v, empty(), true, false)
        .system()
        .run(&p);
    fails(&r, NOT_SIGNER);
}

// ------------------------------------------------------------------------------------- vesting

#[test]
fn vesting_edgenet_vests_linearly() {
    let mut p = load("vesting", "edgenet");
    let (creator, ben) = (typed(1), typed(2));
    let g = pda(&p, &[b"grant", creator.address.as_ref(), ben.address.as_ref()]);
    let create = |p: &Prog, start: u64, end: u64| {
        Ix::new(0)
            .pq(&creator, true, true, 10 * SOL)
            .acct(g, empty(), true, false)
            .system()
            .arg(ben.address.as_ref())
            .arg(&1000u64.to_le_bytes())
            .arg(&start.to_le_bytes())
            .arg(&end.to_le_bytes())
            .run(p)
    };
    fails(&create(&p, 500, 500), 6001);
    fails(&create(&p, 0, 80_000_001), 6001);
    let r = create(&p, 100, 1100);
    ok(&r);
    let mut grant = account(&r, &g).clone();
    let rent = p.vm.sysvars.rent.minimum_balance(grant.data.len());
    assert_eq!(grant.lamports, rent + 1000);

    let claim = |p: &Prog, who: &Pq, grant: &Account| {
        Ix::new(1).pq(who, true, true, SOL).acct(g, grant.clone(), true, false).run(p)
    };
    p.vm.warp_to_slot(50);
    fails(&claim(&p, &ben, &grant), 6002);
    p.vm.warp_to_slot(600);
    fails(&claim(&p, &creator, &grant), HAS_ONE);
    let r = claim(&p, &ben, &grant);
    ok(&r);
    assert_eq!(account(&r, &ben.address).lamports, SOL + 500);
    grant = account(&r, &g).clone();
    fails(&claim(&p, &ben, &grant), 6002);
    p.vm.warp_to_slot(5000);
    let r = claim(&p, &ben, &grant);
    ok(&r);
    grant = account(&r, &g).clone();
    assert_eq!(grant.lamports, rent);
    assert_eq!(u64_at(&grant.data, 80), 1000);
    fails(&claim(&p, &ben, &grant), 6002);
    println!("vesting claim: {} CU", r.compute_units_consumed);
}
