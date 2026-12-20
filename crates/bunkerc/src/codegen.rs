//! Rust (Pinocchio 0.12) from the checked program. The output is meant to be read: auditors review
//! it like any hand-written Pinocchio program, and `cargo build-sbf` compiles it.

use crate::ir::*;
use std::fmt::Write;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn bytes(b: &[u8]) -> String {
    let parts: Vec<String> = b.iter().map(|x| x.to_string()).collect();
    format!("[{}]", parts.join(", "))
}

/// A byte-string literal for a seed, readable when it's plain ASCII.
fn byte_lit(b: &[u8]) -> String {
    if b.iter().all(|&c| (0x20..0x7f).contains(&c) && c != b'"' && c != b'\\') {
        format!("&b\"{}\"[..]", String::from_utf8_lossy(b))
    } else {
        format!("&{}[..]", bytes(b))
    }
}

fn docs(out: &mut String, ind: &str, d: &[String]) {
    for l in d {
        let _ = writeln!(out, "{ind}///{}{l}", if l.is_empty() { "" } else { " " });
    }
}

fn paren(e: &Expr) -> String {
    match e.kind {
        ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Local(_) | ExprKind::Const(_) | ExprKind::Field { .. } => ex(e),
        _ => format!("({})", ex(e)),
    }
}

pub fn ex(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(v) => format!("{v}{}", e.ty.rust()),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Local(n) | ExprKind::Const(n) => n.clone(),
        ExprKind::Field { acct, field } => format!("{acct}_state.{field}"),
        ExprKind::Key(a) => format!("*{a}.address()"),
        ExprKind::Lamports(a) => format!("{a}.lamports()"),
        ExprKind::Clock(f) => format!(
            "clock.{}",
            match f {
                ClockField::Slot => "slot",
                ClockField::Epoch => "epoch",
                ClockField::UnixTimestamp => "unix_timestamp",
            }
        ),
        ExprKind::Unary(UnOp::Not, x) => format!("!{}", paren(x)),
        ExprKind::Unary(UnOp::Neg, x) => format!("{}.checked_neg().ok_or(BunkerError::Overflow)?", paren(x)),
        ExprKind::Binary(op, l, r) => {
            let checked = |m: &str, err: &str| format!("{}.{m}({}).ok_or(BunkerError::{err})?", paren(l), ex(r));
            match op {
                BinOp::Add => checked("checked_add", "Overflow"),
                BinOp::Sub => checked("checked_sub", "Overflow"),
                BinOp::Mul => checked("checked_mul", "Overflow"),
                BinOp::Div => checked("checked_div", "DivideByZero"),
                BinOp::Rem => checked("checked_rem", "DivideByZero"),
                _ => format!("{} {} {}", paren(l), op.text(), paren(r)),
            }
        }
        ExprKind::Cast(x) => {
            if x.ty.fits_in(e.ty) {
                format!("({} as {})", paren(x), e.ty.rust())
            } else {
                format!("{}::try_from({}).map_err(|_| ProgramError::from(BunkerError::Overflow))?", e.ty.rust(), ex(x))
            }
        }
        ExprKind::Builtin(b, a) => {
            let args: Vec<String> = a.iter().map(ex).collect();
            match b {
                Builtin::Min => format!("core::cmp::min({})", args.join(", ")),
                Builtin::Max => format!("core::cmp::max({})", args.join(", ")),
                Builtin::MulDiv => format!("bunker_rt::mul_div({})?", args.join(", ")),
                Builtin::MulDivUp => format!("bunker_rt::mul_div_up({})?", args.join(", ")),
            }
        }
        ExprKind::Call(f, a) => {
            let args: Vec<String> = a.iter().map(ex).collect();
            format!("{f}({})?", args.join(", "))
        }
    }
}

fn assign_rhs(target: &str, op: AssignOp, v: &Expr) -> String {
    let checked = |m: &str| format!("{target}.{m}({}).ok_or(BunkerError::Overflow)?", ex(v));
    match op {
        AssignOp::Set => ex(v),
        AssignOp::Add => checked("checked_add"),
        AssignOp::Sub => checked("checked_sub"),
        AssignOp::Mul => checked("checked_mul"),
    }
}

struct Gen<'p> {
    p: &'p Program,
    out: String,
}

impl<'p> Gen<'p> {
    fn line(&mut self, ind: usize, s: impl AsRef<str>) {
        let _ = writeln!(self.out, "{}{}", "    ".repeat(ind), s.as_ref());
    }

    /// The `&[u8]` expressions of an account's seeds, after the bump.
    fn seed_slices(&self, acct: &Acct) -> Vec<String> {
        acct.seeds
            .as_ref()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, s)| match s {
                SeedPart::Bytes(b) => byte_lit(b),
                SeedPart::Key(a) => format!("&{a}.address().as_array()[..]"),
                SeedPart::Value(e) => match e.ty {
                    Ty::Address => format!("&__seed_{}_{i}.as_array()[..]", acct.name),
                    _ => format!("&__seed_{}_{i}[..]", acct.name),
                },
            })
            .collect()
    }

    /// Binds the byte values of an account's computed seeds.
    fn seed_values(&mut self, ind: usize, acct: &Acct) {
        for (i, s) in acct.seeds.as_ref().unwrap().iter().enumerate() {
            if let SeedPart::Value(e) = s {
                let v = match e.ty {
                    Ty::U8 => format!("[{}]", ex(e)),
                    Ty::Bool => format!("[{} as u8]", paren(e)),
                    Ty::Address => ex(e),
                    _ => format!("{}.to_le_bytes()", paren(e)),
                };
                self.line(ind, format!("let __seed_{}_{i} = {v};", acct.name));
            }
        }
    }

    /// `let <name>_signer_seeds = [Seed::from(..), .., Seed::from(&[bump])];` for a PDA that signs.
    fn signer_seeds(&mut self, ind: usize, acct: &Acct) {
        let parts: Vec<String> = self.seed_slices(acct).into_iter().map(|s| format!("Seed::from({s})")).collect();
        self.line(ind, format!("let __bump = [{}_bump];", acct.name));
        self.line(ind, format!("let __seeds = [{}, Seed::from(&__bump)];", parts.join(", ")));
    }

    fn stmts(&mut self, ind: usize, body: &[Stmt], instr: Option<&Instr>) {
        for s in body {
            self.stmt(ind, s, instr);
        }
    }

    fn stmt(&mut self, ind: usize, s: &Stmt, instr: Option<&Instr>) {
        match s {
            Stmt::Let { name, ty, value } => self.line(ind, format!("let mut {name}: {} = {};", ty.rust(), ex(value))),
            Stmt::SetLocal { name, op, value } => self.line(ind, format!("{name} = {};", assign_rhs(name, *op, value))),
            Stmt::SetField { acct, field, op, value } => {
                let t = format!("{acct}_state.{field}");
                self.line(ind, format!("{t} = {};", assign_rhs(&t, *op, value)))
            }
            Stmt::Require { cond, error } => {
                self.line(ind, format!("if !{} {{", paren(cond)));
                self.line(ind + 1, format!("return Err(Error::{error}.into());"));
                self.line(ind, "}");
            }
            Stmt::Fail { error } => self.line(ind, format!("return Err(Error::{error}.into());")),
            Stmt::If { cond, then, els } => {
                self.line(ind, format!("if {} {{", ex(cond)));
                self.stmts(ind + 1, then, instr);
                match els {
                    Some(e) => {
                        self.line(ind, "} else {");
                        self.stmts(ind + 1, e, instr);
                        self.line(ind, "}");
                    }
                    None => self.line(ind, "}"),
                }
            }
            Stmt::Emit { event, values } => {
                let ev = &self.p.events[*event];
                self.line(ind, format!("{{ // emit {}", ev.name));
                for (i, v) in values.iter().enumerate() {
                    self.line(ind + 1, format!("let __e{i} = {};", ex(v)));
                }
                self.line(ind + 1, format!("let mut __buf = [0u8; {}];", ev.len));
                let mut w = format!("Writer::new(&mut __buf).bytes(&EVENT_{})", ev.name.to_uppercase());
                for (i, f) in ev.fields.iter().enumerate() {
                    if f.ty == Ty::Address {
                        let _ = write!(w, ".address(&__e{i})");
                    } else {
                        let _ = write!(w, ".{}(__e{i})", f.ty.rw());
                    }
                }
                self.line(ind + 1, format!("{w};"));
                self.line(ind + 1, "bunker_rt::emit(&__buf);");
                self.line(ind, "}");
            }
            Stmt::Return(Some(v)) => self.line(ind, format!("return Ok({});", ex(v))),
            Stmt::Return(None) => self.line(ind, "break 'body;"),
            Stmt::SolTransfer { from, to, amount, signed_by_seeds } => {
                if *signed_by_seeds {
                    let acct = instr.unwrap().accounts.iter().find(|a| &a.name == from).unwrap().clone();
                    self.line(ind, "{");
                    self.line(ind + 1, format!("let __amount = {};", ex(amount)));
                    self.signer_seeds(ind + 1, &acct);
                    self.line(ind + 1, format!("bunker_rt::transfer({from}, {to}, __amount, &[Signer::from(&__seeds)])?;"));
                    self.line(ind, "}");
                } else {
                    self.line(ind, format!("bunker_rt::transfer({from}, {to}, {}, &[])?;", ex(amount)));
                }
            }
            Stmt::Pay { from, to, amount } => self.line(ind, format!("bunker_rt::pay({from}, {to}, {})?;", ex(amount))),
            Stmt::Log(m) => self.line(ind, format!("bunker_rt::log({m:?});")),
        }
    }

    fn header(&mut self, source: &str) {
        let p = self.p;
        for l in &p.docs {
            self.line(0, format!("//! {l}"));
        }
        if !p.docs.is_empty() {
            self.line(0, "//!");
        }
        self.line(0, format!(
            "//! Generated by bunkerc {VERSION} from `{source}` for Solana {}. Edit the .bunker file, not this one.",
            p.target.name()
        ));
        self.line(0, match p.target {
            Target::Edgenet => "//! Every `pq signer` is an ML-DSA-44 typed signer (SIMD-0759), proved by 33 bytes at the start of the data.",
            Target::Mainnet => "//! Every `pq signer` is the dev wallet of a Bunker PQ vault; its Vector account is the account after it.",
        });
        self.line(0, "#![cfg_attr(target_os = \"solana\", no_std)]");
        self.line(0, "#![allow(unused_mut, unused_variables, unused_parens, unused_labels, unused_imports, dead_code, unused_braces, clippy::all)]");
        self.line(0, "");
        self.line(0, "use bunker_rt::{err, AccountView, Address, BunkerError, ProgramError, ProgramResult, Reader, Seed, Signer, Sysvar, Writer};");
        self.line(0, "");
        self.line(0, format!("/// This program's address: {}.", crate::b58::encode(&p.id)));
        self.line(0, format!("pub const ID: Address = Address::new_from_array({});", bytes(&p.id)));
        self.line(0, "");
        self.line(0, "#[cfg(target_os = \"solana\")]");
        self.line(0, "mod entry {");
        self.line(1, "pinocchio::program_entrypoint!(crate::process_instruction);");
        self.line(1, "pinocchio::no_allocator!();");
        self.line(1, "pinocchio::nostd_panic_handler!();");
        self.line(0, "}");
    }

    fn items(&mut self) {
        let p = self.p;
        for c in &p.consts {
            self.line(0, "");
            docs(&mut self.out, "", &c.docs);
            let v = match &c.value {
                Lit::Int(v) => format!("{v}"),
                Lit::Bool(b) => b.to_string(),
                Lit::Address(a) => format!("Address::new_from_array({})", bytes(a)),
            };
            self.line(0, format!("pub const {}: {} = {v};", c.name, c.ty.rust()));
        }
        if !p.errors.is_empty() {
            self.line(0, "");
            self.line(0, "/// This program's errors (`ProgramError::Custom`, from 6000).");
            self.line(0, "#[derive(Clone, Copy, Debug, PartialEq, Eq)]");
            self.line(0, "#[repr(u32)]");
            self.line(0, "pub enum Error {");
            for e in &p.errors {
                docs(&mut self.out, "    ", &e.docs);
                if let Some(m) = &e.message {
                    self.line(1, format!("/// {m}"));
                }
                self.line(1, format!("{} = {},", e.name, e.code));
            }
            self.line(0, "}");
            self.line(0, "");
            self.line(0, "impl From<Error> for ProgramError {");
            self.line(1, "fn from(e: Error) -> Self {");
            self.line(2, "ProgramError::Custom(e as u32)");
            self.line(1, "}");
            self.line(0, "}");
        }
        for s in &p.states {
            self.line(0, "");
            docs(&mut self.out, "", &s.docs);
            self.line(0, format!("/// Account layout ({} bytes): 8-byte discriminator, then the fields below, little-endian.", s.len));
            self.line(0, "#[derive(Clone, Copy)]");
            self.line(0, format!("pub struct {} {{", s.name));
            for f in &s.fields {
                docs(&mut self.out, "    ", &f.docs);
                self.line(1, format!("/// Offset {}.", f.offset));
                self.line(1, format!("pub {}: {},", f.name, f.ty.rust()));
            }
            self.line(0, "}");
            self.line(0, "");
            self.line(0, format!("impl {} {{", s.name));
            self.line(1, format!("/// sha256(\"account:{}\")[..8]", s.name));
            self.line(1, format!("pub const DISCRIMINATOR: [u8; 8] = {};", bytes(&s.discriminator)));
            self.line(1, format!("pub const LEN: usize = {};", s.len));
            self.line(0, "");
            let zero = |t: Ty| match t {
                Ty::Address => "Address::new_from_array([0; 32])".to_string(),
                Ty::Bool => "false".to_string(),
                _ => "0".to_string(),
            };
            let zs: Vec<String> = s.fields.iter().map(|f| format!("{}: {}", f.name, zero(f.ty))).collect();
            self.line(1, "pub fn zeroed() -> Self {");
            self.line(2, format!("Self {{ {} }}", zs.join(", ")));
            self.line(1, "}");
            self.line(0, "");
            self.line(1, "/// Reads the state after checking the owner, size and discriminator.");
            self.line(1, "pub fn load(a: &AccountView) -> Result<Self, ProgramError> {");
            self.line(2, "let d = bunker_rt::state_data(a, &ID, &Self::DISCRIMINATOR, Self::LEN)?;");
            self.line(2, "let mut r = Reader::new(&d[8..]);");
            let rs: Vec<String> = s.fields.iter().map(|f| format!("{}: r.{}()?", f.name, f.ty.rw())).collect();
            self.line(2, format!("Ok(Self {{ {} }})", rs.join(", ")));
            self.line(1, "}");
            self.line(0, "");
            self.line(1, "pub fn store(&self, a: &mut AccountView) -> ProgramResult {");
            self.line(2, "let mut d = a.try_borrow_mut()?;");
            self.line(2, "if d.len() != Self::LEN {");
            self.line(3, "return err(BunkerError::WrongSize);");
            self.line(2, "}");
            let mut w = String::from("Writer::new(&mut d[..]).bytes(&Self::DISCRIMINATOR)");
            for f in &s.fields {
                if f.ty == Ty::Address {
                    let _ = write!(w, ".address(&self.{})", f.name);
                } else {
                    let _ = write!(w, ".{}(self.{})", f.ty.rw(), f.name);
                }
            }
            self.line(2, format!("{w};"));
            self.line(2, "Ok(())");
            self.line(1, "}");
            self.line(0, "}");
        }
        for e in &p.events {
            self.line(0, "");
            docs(&mut self.out, "", &e.docs);
            let fs: Vec<String> = e.fields.iter().map(|f| format!("{}: {}", f.name, f.ty.name())).collect();
            self.line(0, format!("/// Event `{}` ({} bytes): this tag, then {}.", e.name, e.len, if fs.is_empty() { "nothing".into() } else { fs.join(", ") }));
            self.line(0, format!("pub const EVENT_{}: [u8; 8] = {};", e.name.to_uppercase(), bytes(&e.discriminator)));
        }
        for f in &p.fns {
            self.line(0, "");
            docs(&mut self.out, "", &f.docs);
            let ps: Vec<String> = f.params.iter().map(|(n, t)| format!("{n}: {}", t.rust())).collect();
            self.line(0, format!("fn {}({}) -> Result<{}, ProgramError> {{", f.name, ps.join(", "), f.ret.rust()));
            self.stmts(1, &f.body, None);
            self.line(0, "}");
        }
    }

    fn dispatch(&mut self) {
        let p = self.p;
        self.line(0, "");
        self.line(0, "pub fn process_instruction(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {");
        self.line(1, "if program_id != &ID {");
        self.line(2, "return Err(ProgramError::IncorrectProgramId);");
        self.line(1, "}");
        self.line(1, "match data.split_first() {");
        for i in &p.instructions {
            self.line(2, format!("Some((&{}, rest)) => ix_{}(accounts, rest),", i.tag, i.name));
        }
        self.line(2, "_ => err(BunkerError::UnknownInstruction),");
        self.line(1, "}");
        self.line(0, "}");
    }

    /// The accounts in on-chain order (on mainnet each pq signer is followed by its Vector account).
    fn order(&self, i: &Instr) -> Vec<String> {
        let mut v = Vec::new();
        for a in &i.accounts {
            v.push(a.name.clone());
            if a.kind == AcctKind::PqSigner && self.p.target == Target::Mainnet {
                v.push(format!("{}_vector", a.name));
            }
        }
        v
    }

    fn instruction(&mut self, i: &Instr) {
        let p = self.p;
        self.line(0, "");
        docs(&mut self.out, "", &i.docs);
        if !i.docs.is_empty() {
            self.line(0, "///");
        }
        let accts: Vec<String> = self.order(i).into_iter().map(|n| format!("`{n}`")).collect();
        self.line(0, format!("/// Tag {}. Accounts: {}.", i.tag, if accts.is_empty() { "none".into() } else { accts.join(", ") }));
        self.line(0, format!("pub fn ix_{}(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {{", i.name));
        let order = self.order(i);
        if order.is_empty() {
            self.line(1, "let _ = accounts;");
        } else {
            self.line(1, format!("let [{}, ..] = accounts else {{", order.join(", ")));
            self.line(2, "return Err(ProgramError::NotEnoughAccountKeys);");
            self.line(1, "};");
        }

        // Data: PQ proofs (edgenet), then the parameters; nothing may be left over.
        self.line(1, "let mut r = Reader::new(data);");
        if p.target == Target::Edgenet {
            for a in i.pq_signers() {
                self.line(1, format!("let {}_proof = r.take(bunker_rt::pq::PROOF_LEN)?;", a.name));
            }
        }
        for (n, t) in &i.params {
            self.line(1, format!("let {n}: {} = r.{}()?;", t.rust(), t.rw()));
        }
        self.line(1, "r.done()?;");

        // Phase 1: who signed, which programs, what may be written.
        for a in &i.accounts {
            let n = &a.name;
            match a.kind {
                AcctKind::PqSigner => match p.target {
                    Target::Edgenet => self.line(1, format!("bunker_rt::pq::typed_signer({n}, {n}_proof)?;")),
                    Target::Mainnet => self.line(1, format!("bunker_rt::pq::vault_signer({n}, {n}_vector)?;")),
                },
                AcctKind::FeePayer => self.line(1, format!("bunker_rt::signer({n})?;")),
                AcctKind::Program(pn) => self.line(1, format!("bunker_rt::is({n}, &bunker_rt::ids::{})?;", pn.rust_id())),
                _ => {}
            }
            if a.writable {
                self.line(1, format!("bunker_rt::writable({n})?;"));
            }
        }

        // Two state accounts, one of them written, must be different accounts: each is loaded into
        // its own copy, so an alias would let the last store win (and, say, add to a balance from
        // nothing).
        let states: Vec<&Acct> = i.accounts.iter().filter(|a| matches!(a.kind, AcctKind::State(_))).collect();
        for (x, a) in states.iter().enumerate() {
            for b in &states[x + 1..] {
                if a.writable || b.writable {
                    self.line(1, format!("if {}.address() == {}.address() {{", a.name, b.name));
                    self.line(2, "return err(BunkerError::SameAccount);");
                    self.line(1, "}");
                }
            }
        }

        // Phase 2, in declaration order: addresses, seeds, state.
        for a in &i.accounts {
            let n = &a.name;
            if let Some(e) = &a.address {
                self.line(1, format!("bunker_rt::is({n}, &{})?;", paren(e)));
            }
            let st = match a.kind {
                AcctKind::State(si) => Some(&p.states[si]),
                _ => None,
            };
            if let Some(s) = st {
                if a.init {
                    self.seed_values(1, a);
                    let slices = self.seed_slices(a).join(", ");
                    self.line(1, format!("let {n}_bump = bunker_rt::find_pda({n}, &[{slices}], &ID)?;"));
                    self.line(1, "{");
                    self.signer_seeds(2, a);
                    self.line(2, format!("bunker_rt::init_pda({}, {n}, {}::LEN, &ID, &[Signer::from(&__seeds)])?;", a.payer.as_ref().unwrap(), s.name));
                    self.line(1, "}");
                    self.line(1, format!("let mut {n}_state = {}::zeroed();", s.name));
                    if s.has_bump {
                        self.line(1, format!("{n}_state.bump = {n}_bump;"));
                    }
                } else {
                    self.line(1, format!("let mut {n}_state = {}::load({n})?;", s.name));
                    if a.seeds.is_some() {
                        self.seed_values(1, a);
                        let slices = self.seed_slices(a).join(", ");
                        if s.has_bump {
                            self.line(1, format!("bunker_rt::check_pda({n}, &[{slices}], {n}_state.bump, &ID)?;"));
                            self.line(1, format!("let {n}_bump = {n}_state.bump;"));
                        } else {
                            self.line(1, format!("let {n}_bump = bunker_rt::find_pda({n}, &[{slices}], &ID)?;"));
                        }
                    }
                    for f in &a.has_one {
                        self.line(1, format!("if {n}_state.{f} != *{f}.address() {{"));
                        self.line(2, "return err(BunkerError::HasOne);");
                        self.line(1, "}");
                    }
                }
            } else if a.seeds.is_some() {
                self.seed_values(1, a);
                let slices = self.seed_slices(a).join(", ");
                self.line(1, format!("let {n}_bump = bunker_rt::find_pda({n}, &[{slices}], &ID)?;"));
            }
        }

        if i.uses_clock {
            self.line(1, "let clock = bunker_rt::Clock::get()?;");
        }
        if i.uses_return {
            self.line(1, "'body: {");
            self.stmts(2, &i.body, Some(i));
            self.line(1, "}");
        } else {
            self.stmts(1, &i.body, Some(i));
        }
        for a in &i.accounts {
            if let AcctKind::State(_) = a.kind {
                if a.writable {
                    self.line(1, format!("{0}_state.store({0})?;", a.name));
                }
            }
        }
        self.line(1, "Ok(())");
        self.line(0, "}");
    }
}

/// The program's `src/lib.rs`.
pub fn lib_rs(p: &Program, source: &str) -> String {
    let mut g = Gen { p, out: String::new() };
    g.header(source);
    g.items();
    g.dispatch();
    for i in &p.instructions {
        g.instruction(i);
    }
    g.out
}

/// The program's `Cargo.toml`. `runtime` is the path of the bunker-rt crate.
pub fn cargo_toml(p: &Program, source: &str, runtime: &str) -> String {
    format!(
        r#"# Generated by bunkerc {VERSION} from `{source}`. Edit the .bunker file, not this one.
[package]
name = "{name}"
version = "0.1.0"
edition = "2021"
publish = false

[lib]
crate-type = ["cdylib", "lib"]

[dependencies]
bunker-rt = {{ path = "{runtime}" }}
pinocchio = {{ version = "0.12.0", default-features = false, features = ["cpi", "copy"] }}

[profile.release]
overflow-checks = true
lto = "fat"
codegen-units = 1

[lints.rust]
unexpected_cfgs = {{ level = "warn", check-cfg = ['cfg(target_os, values("solana"))'] }}

[workspace]
"#,
        name = p.name
    )
}
