//! The basic programs in examplescode/, each run for both targets: the same test body, with an
//! ML-DSA-44 typed signer on edgenet and the dev wallet of an ML-DSA-44 Bunker PQ vault on mainnet.

use bunkerlang_vm_tests::*;
use mollusk_svm::result::InstructionResult;

const ALREADY_INITIALIZED: u32 = 0xB009;
const INSUFFICIENT_FUNDS: u32 = 0xB00D;

fn le(v: u64) -> [u8; 8] {
    v.to_le_bytes()
}

// --------------------------------------------------------------------------------------- hello

#[test]
fn hello_needs_a_pq_signer() {
    for t in TARGETS {
        let p = load("hello", t);
        let user = pq_signer(t, 1);
        let r = Ix::new(0).pq(&user, false, true, SOL).run(&p);
        ok(&r);
        println!("hello say_hello ({t}): {} CU", r.compute_units_consumed);
        fails(&Ix::new(0).pq(&impostor(t, 1), false, true, SOL).run(&p), NOT_PQ_SIGNER);
        fails(&Ix::new(0).pq(&user, false, false, SOL).run(&p), NOT_SIGNER);
        fails(&Ix::new(0).pq(&user, false, true, SOL).arg(&[0]).run(&p), BAD_DATA);
    }
}

// -------------------------------------------------------------------------------------- tipjar

#[test]
fn tipjar_anyone_tips_only_the_pq_owner_withdraws() {
    for t in TARGETS {
        let p = load("tipjar", t);
        let owner = pq_signer(t, 1);
        let jar = pda(&p, &[b"jar", owner.address.as_ref()]);
        let r = Ix::new(0).pq(&owner, true, true, 10 * SOL).acct(jar, empty(), true, false).system().run(&p);
        ok(&r);
        let rent = p.vm.sysvars.rent.minimum_balance(57);
        let mut jar_acct = account(&r, &jar).clone();
        assert_eq!(jar_acct.data.len(), 57);
        assert_eq!(&jar_acct.data[8..40], owner.address.as_ref());

        // Two tips from ordinary Ed25519 wallets.
        let tip = |acct: Account, from: Address, amount: u64| {
            Ix::new(1).acct(from, wallet(5 * SOL), true, true).acct(jar, acct, true, false).system().arg(&le(amount)).run(&p)
        };
        for (i, amount) in [(1u8, 300_000_000u64), (2, 200_000_000)] {
            let r = tip(jar_acct.clone(), ed25519(i), amount);
            ok(&r);
            if i == 1 {
                println!("tipjar tip by an Ed25519 wallet ({t}): {} CU", r.compute_units_consumed);
            }
            jar_acct = account(&r, &jar).clone();
        }
        assert_eq!(u64_at(&jar_acct.data, 40), 2);
        assert_eq!(u64_at(&jar_acct.data, 48), 500_000_000);
        assert_eq!(jar_acct.lamports, rent + 500_000_000);
        fails(&tip(jar_acct.clone(), ed25519(3), 0), 6000);
        // The tipper must sign.
        let r = Ix::new(1).acct(ed25519(3), wallet(SOL), true, false).acct(jar, jar_acct.clone(), true, false).system().arg(&le(1)).run(&p);
        fails(&r, NOT_SIGNER);

        let withdraw = |s: &Pq, amount: u64| Ix::new(2).pq(s, true, true, SOL).acct(jar, jar_acct.clone(), true, false).arg(&le(amount)).run(&p);
        // An ordinary wallet and another PQ wallet can't take the tips.
        fails(&withdraw(&impostor(t, 1), 1), NOT_PQ_SIGNER);
        fails(&withdraw(&pq_signer(t, 2), 1), WRONG_SEEDS);
        // The jar keeps its rent.
        fails(&withdraw(&owner, 500_000_001), INSUFFICIENT_FUNDS);
        let r = withdraw(&owner, 500_000_000);
        ok(&r);
        println!("tipjar withdraw ({t}): {} CU", r.compute_units_consumed);
        assert_eq!(account(&r, &owner.address).lamports, SOL + 500_000_000);
        assert_eq!(account(&r, &jar).lamports, rent);
    }
}

// -------------------------------------------------------------------------------------- escrow

fn escrow_make(p: &Prog, maker: &Pq, seq: u64, taker: &Address, amount: u64, deadline: u64) -> (Address, InstructionResult) {
    let e = pda(p, &[b"escrow", maker.address.as_ref(), &le(seq)]);
    let r = Ix::new(0)
        .pq(maker, true, true, 10 * SOL)
        .acct(e, empty(), true, false)
        .system()
        .arg(&le(seq))
        .arg(taker.as_ref())
        .arg(&le(amount))
        .arg(&le(deadline))
        .run(p);
    (e, r)
}

#[test]
fn escrow_taker_claims_before_the_deadline() {
    for t in TARGETS {
        let mut p = load("escrow", t);
        p.vm.warp_to_slot(10);
        let (maker, taker) = (pq_signer(t, 1), pq_signer(t, 2));
        let (e, r) = escrow_make(&p, &maker, 7, &taker.address, 2 * SOL, 100);
        ok(&r);
        println!("escrow make ({t}): {} CU", r.compute_units_consumed);
        let acct = account(&r, &e).clone();
        assert_eq!(acct.data.len(), 98);
        assert_eq!(acct.lamports, p.vm.sysvars.rent.minimum_balance(98) + 2 * SOL);
        assert_eq!(account(&r, &maker.address).lamports, 10 * SOL - acct.lamports);

        let claim = |s: &Pq, a: Account| Ix::new(1).pq(s, true, true, SOL).acct(e, a, true, false).run(&p);
        fails(&claim(&pq_signer(t, 3), acct.clone()), HAS_ONE);
        fails(&claim(&impostor(t, 2), acct.clone()), NOT_PQ_SIGNER);
        // The maker can't take it back early.
        fails(&Ix::new(2).pq(&maker, true, true, SOL).acct(e, acct.clone(), true, false).run(&p), 6002);
        let r = claim(&taker, acct.clone());
        ok(&r);
        println!("escrow claim ({t}): {} CU", r.compute_units_consumed);
        assert_eq!(account(&r, &taker.address).lamports, 3 * SOL);
        let done = account(&r, &e).clone();
        assert_eq!(done.data[96], 1);
        fails(&claim(&taker, done.clone()), 6003);
        fails(&Ix::new(2).pq(&maker, true, true, SOL).acct(e, done, true, false).run(&p), 6003);
    }
}

#[test]
fn escrow_maker_refunds_after_the_deadline() {
    for t in TARGETS {
        let mut p = load("escrow", t);
        p.vm.warp_to_slot(10);
        let (maker, taker) = (pq_signer(t, 1), pq_signer(t, 2));
        // A deadline that has already come, and a zero amount, are refused.
        fails(&escrow_make(&p, &maker, 1, &taker.address, SOL, 10).1, 6001);
        fails(&escrow_make(&p, &maker, 1, &taker.address, 0, 100).1, 6000);
        let (e, r) = escrow_make(&p, &maker, 1, &taker.address, SOL, 100);
        ok(&r);
        let acct = account(&r, &e).clone();
        p.vm.warp_to_slot(100);
        fails(&Ix::new(1).pq(&taker, true, true, SOL).acct(e, acct.clone(), true, false).run(&p), 6001);
        fails(&Ix::new(2).pq(&taker, true, true, SOL).acct(e, acct.clone(), true, false).run(&p), HAS_ONE);
        let r = Ix::new(2).pq(&maker, true, true, SOL).acct(e, acct, true, false).run(&p);
        ok(&r);
        assert_eq!(account(&r, &maker.address).lamports, 2 * SOL);
    }
}

// ---------------------------------------------------------------------------------------- poll

#[test]
fn poll_one_vote_per_pq_voter() {
    for t in TARGETS {
        let mut p = load("poll", t);
        p.vm.warp_to_slot(10);
        let creator = pq_signer(t, 1);
        let poll = pda(&p, &[b"poll", creator.address.as_ref(), &le(1)]);
        let create = |p: &Prog, ends: u64| Ix::new(0).pq(&creator, true, true, 10 * SOL).acct(poll, empty(), true, false).system().arg(&le(1)).arg(&le(ends)).run(p);
        fails(&create(&p, 10), 6000);
        let r = create(&p, 100);
        ok(&r);
        let mut poll_acct = account(&r, &poll).clone();
        assert_eq!(poll_acct.data.len(), 73);

        let ballot_of = |p: &Prog, v: &Pq| pda(p, &[b"ballot", poll.as_ref(), v.address.as_ref()]);
        let vote = |p: &Prog, v: &Pq, poll_acct: Account, ballot: Address, ballot_acct: Account, approve: bool| {
            Ix::new(1)
                .pq(v, true, true, SOL)
                .acct(poll, poll_acct, true, false)
                .acct(ballot, ballot_acct, true, false)
                .system()
                .arg(&[approve as u8])
                .run(p)
        };
        let mut ballots = Vec::new();
        for (seed, approve) in [(2u8, true), (3, true), (4, false)] {
            let v = pq_signer(t, seed);
            let b = ballot_of(&p, &v);
            let r = vote(&p, &v, poll_acct.clone(), b, empty(), approve);
            ok(&r);
            if seed == 2 {
                println!("poll vote ({t}): {} CU", r.compute_units_consumed);
            }
            poll_acct = account(&r, &poll).clone();
            let ballot = account(&r, &b).clone();
            assert_eq!(&ballot.data[40..72], v.address.as_ref());
            assert_eq!(ballot.data[72], approve as u8);
            ballots.push((v, b, ballot));
        }
        assert_eq!((u64_at(&poll_acct.data, 48), u64_at(&poll_acct.data, 56)), (2, 1));

        // Voting twice: the voter's ballot exists, and no other address passes as it.
        let (v, b, ballot) = ballots[0].clone();
        fails(&vote(&p, &v, poll_acct.clone(), b, ballot, false), ALREADY_INITIALIZED);
        fails(&vote(&p, &v, poll_acct.clone(), ballot_of(&p, &pq_signer(t, 9)), empty(), false), WRONG_SEEDS);
        // Ordinary wallets can't vote.
        let fake = impostor(t, 5);
        fails(&vote(&p, &fake, poll_acct.clone(), ballot_of(&p, &fake), empty(), true), NOT_PQ_SIGNER);
        // After the end, no more votes.
        p.vm.warp_to_slot(100);
        let late = pq_signer(t, 6);
        fails(&vote(&p, &late, poll_acct, ballot_of(&p, &late), empty(), true), 6001);
    }
}

// -------------------------------------------------------------------------------------- config

#[test]
fn config_admin_hands_over_only_to_a_pq_key() {
    for t in TARGETS {
        let p = load("config", t);
        let (a, b) = (pq_signer(t, 1), pq_signer(t, 2));
        let cfg = pda(&p, &[b"config", a.address.as_ref()]);
        let init = |fee: u16| Ix::new(0).pq(&a, true, true, 10 * SOL).acct(cfg, empty(), true, false).system().arg(&fee.to_le_bytes()).run(&p);
        fails(&init(1001), 6000);
        let r = init(100);
        ok(&r);
        let mut acct = account(&r, &cfg).clone();
        assert_eq!(acct.data.len(), 76);
        assert_eq!(&acct.data[40..72], &[0; 32]);

        // tag, signer, data → result, keeping the config's new state on success.
        let step = |acct: &mut Account, tag: u8, s: &Pq, data: &[u8]| -> InstructionResult {
            let r = Ix::new(tag).pq(s, false, true, SOL).acct(cfg, acct.clone(), true, false).arg(data).run(&p);
            if matches!(r.program_result, ProgramResult::Success) {
                *acct = account(&r, &cfg).clone();
            }
            r
        };
        let r = step(&mut acct, 1, &a, &250u16.to_le_bytes());
        ok(&r);
        println!("config set_fee ({t}): {} CU", r.compute_units_consumed);
        fails(&step(&mut acct, 1, &a, &1001u16.to_le_bytes()), 6000);
        fails(&step(&mut acct, 1, &b, &1u16.to_le_bytes()), HAS_ONE);
        ok(&step(&mut acct, 2, &a, &[1]));
        fails(&step(&mut acct, 1, &a, &1u16.to_le_bytes()), 6001);
        ok(&step(&mut acct, 2, &a, &[0]));

        // Proposing an ordinary wallet is allowed, but it can never accept.
        let plain = ed25519(7);
        ok(&step(&mut acct, 3, &a, plain.as_ref()));
        let mut posing = impostor(t, 7);
        posing.address = plain;
        fails(&step(&mut acct, 4, &posing, &[]), NOT_PQ_SIGNER);

        // Propose b; only b can accept.
        ok(&step(&mut acct, 3, &a, b.address.as_ref()));
        fails(&step(&mut acct, 4, &pq_signer(t, 3), &[]), HAS_ONE);
        let r = step(&mut acct, 4, &b, &[]);
        ok(&r);
        println!("config accept_admin ({t}): {} CU", r.compute_units_consumed);
        assert_eq!(&acct.data[8..40], b.address.as_ref());
        assert_eq!(&acct.data[40..72], &[0; 32]);
        fails(&step(&mut acct, 1, &a, &5u16.to_le_bytes()), HAS_ONE);
        ok(&step(&mut acct, 1, &b, &5u16.to_le_bytes()));
        assert_eq!(u16::from_le_bytes([acct.data[72], acct.data[73]]), 5);
    }
}
