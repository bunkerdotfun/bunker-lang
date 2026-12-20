//! The checker: resolves names, types every expression and decides every account check. This is
//! where BunkerLang's rules live:
//!
//! - a signer is either a `pq signer`, which may authorize, or a `fee_payer`, which only pays;
//!   a plain `signer` is an error;
//! - a fee payer's address can't be read, stored, compared, used as a seed or emitted, so no
//!   Ed25519 key can ever become an authority of the program's state;
//! - arithmetic is checked, casts that can lose bits are checked, state types carry a
//!   discriminator, and `init` only creates program addresses.

use crate::ast::{self, AccountKind, Modifier};
use crate::b58;
use crate::diag::{Diag, Span};
use crate::ir::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, Diag>;

#[derive(Debug)]
pub struct Checked {
    pub program: Program,
    pub warnings: Vec<Diag>,
}

const RESERVED: &[&str] = &[
    // BunkerLang
    "program", "id", "const", "state", "event", "error", "instruction", "fn", "let", "if", "else", "require", "emit",
    "return", "fail", "true", "false", "as", "pq", "signer", "fee_payer", "account", "clock", "sol", "pay", "log",
    "min", "max", "mul_div", "mul_div_up", "key", "lamports",
    // Rust
    "abstract", "async", "await", "become", "box", "break", "continue", "crate", "do", "dyn", "enum", "extern",
    "final", "for", "impl", "in", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "self", "Self", "static", "struct", "super", "trait", "try", "type", "typeof", "union", "unsafe", "unsized",
    "use", "virtual", "where", "while", "yield",
    // names the generated code uses
    "ID", "Error", "process_instruction", "Reader", "Writer", "Address", "AccountView", "ProgramError",
    "ProgramResult", "BunkerError", "Seed", "Signer", "bunker_rt", "pinocchio", "core", "std", "entry", "accounts",
    "data", "r", "err",
];

/// Suffixes of the names the generated code makes from account names.
const GENERATED_SUFFIXES: &[&str] = &["_state", "_bump", "_proof", "_vector", "_seeds", "_signer"];

fn name_ok(id: &ast::Ident, what: &str) -> R<()> {
    let n = &id.name;
    if RESERVED.contains(&n.as_str()) {
        return Err(Diag::new(id.span, format!("`{n}` is reserved and can't name {what}")));
    }
    if n.starts_with("__") || n.starts_with("ix_") {
        return Err(Diag::new(id.span, format!("names starting with `{}` are kept for generated code", &n[..3.min(n.len())])));
    }
    if let Some(s) = GENERATED_SUFFIXES.iter().find(|s| n.ends_with(**s)) {
        return Err(Diag::new(id.span, format!("names ending in `{s}` are kept for generated code")));
    }
    Ok(())
}

fn discriminator(kind: &str, name: &str) -> [u8; 8] {
    let h = Sha256::digest(format!("{kind}:{name}").as_bytes());
    h[..8].try_into().unwrap()
}

fn ty(t: &ast::TypeRef) -> R<Ty> {
    Ty::parse(&t.name).ok_or_else(|| {
        Diag::new(t.span, format!("unknown type `{}`", t.name)).help("types: u8, u16, u32, u64, u128, i64, bool, address")
    })
}

struct Globals {
    consts: HashMap<String, Ty>,
    states: Vec<State>,
    state_idx: HashMap<String, usize>,
    events: Vec<Event>,
    event_idx: HashMap<String, usize>,
    errors: HashSet<String>,
    fns: HashMap<String, (Vec<Ty>, Ty)>,
}

#[derive(Clone)]
struct AcctInfo {
    kind: AcctKind,
    writable: bool,
}

struct Body<'g> {
    g: &'g Globals,
    accts: HashMap<String, AcctInfo>,
    /// State accounts whose fields can be read here (in seeds: only those declared earlier).
    readable: HashSet<String>,
    /// Accounts with `seeds(...)`: PDAs this program can sign for.
    seeded: HashSet<String>,
    params: HashSet<String>,
    scopes: Vec<HashMap<String, Ty>>,
    /// `Some(return type)` in a function.
    ret: Option<Ty>,
    in_instr: bool,
    has_system: bool,
    uses_clock: bool,
    uses_return: bool,
    paid: bool,
    warnings: Vec<Diag>,
}

fn fold(op: ast::BinOp, a: u128, b: u128) -> Option<u128> {
    use ast::BinOp::*;
    match op {
        Add => a.checked_add(b),
        Sub => a.checked_sub(b),
        Mul => a.checked_mul(b),
        Div => a.checked_div(b),
        Rem => a.checked_rem(b),
        _ => None,
    }
}

impl<'g> Body<'g> {
    fn new(g: &'g Globals) -> Self {
        Self {
            g,
            accts: HashMap::new(),
            readable: HashSet::new(),
            seeded: HashSet::new(),
            params: HashSet::new(),
            scopes: vec![HashMap::new()],
            ret: None,
            in_instr: false,
            has_system: false,
            uses_clock: false,
            uses_return: false,
            paid: false,
            warnings: Vec::new(),
        }
    }

    fn local(&self, n: &str) -> Option<Ty> {
        self.scopes.iter().rev().find_map(|s| s.get(n).copied())
    }

    fn declare(&mut self, id: &ast::Ident, t: Ty) -> R<()> {
        name_ok(id, "a value")?;
        let n = &id.name;
        if self.local(n).is_some() || self.accts.contains_key(n) || self.g.consts.contains_key(n) {
            return Err(Diag::new(id.span, format!("`{n}` is already defined here")).help("pick another name"));
        }
        self.scopes.last_mut().unwrap().insert(n.clone(), t);
        Ok(())
    }

    // ------------------------------------------------------------ expressions

    /// Checks `want` against an expression's type. An untyped number takes the type, if it fits.
    fn coerce(&self, (e, lit): (Expr, bool), want: Ty, span: Span) -> R<Expr> {
        if lit {
            let ExprKind::Int(v) = e.kind else { unreachable!() };
            if !want.is_int() {
                return Err(Diag::new(span, format!("expected {}, found a number", want.name())));
            }
            if v > want.max() {
                return Err(Diag::new(span, format!("{v} doesn't fit in {}", want.name())));
            }
            return Ok(Expr { kind: ExprKind::Int(v), ty: want });
        }
        if e.ty == want {
            return Ok(e);
        }
        let d = Diag::new(span, format!("expected {}, found {}", want.name(), e.ty.name()));
        Err(if e.ty.is_int() && want.is_int() { d.help(format!("convert it with `as {}`", want.name())) } else { d })
    }

    /// An untyped number becomes u64 (u128 if it doesn't fit).
    fn concrete(&self, (e, lit): (Expr, bool)) -> Expr {
        if lit {
            let ExprKind::Int(v) = e.kind else { unreachable!() };
            let ty = if v > u64::MAX as u128 { Ty::U128 } else { Ty::U64 };
            Expr { kind: ExprKind::Int(v), ty }
        } else {
            e
        }
    }

    fn typed(&mut self, e: &ast::Expr, want: Ty) -> R<Expr> {
        let x = self.expr(e, Some(want))?;
        self.coerce(x, want, e.span)
    }

    fn boolean(&mut self, e: &ast::Expr) -> R<Expr> {
        let x = self.expr(e, Some(Ty::Bool))?;
        self.coerce(x, Ty::Bool, e.span).map_err(|d| d.help("conditions are bool: compare with `==`, `<`, ..."))
    }

    /// Two operands of one type.
    fn pair(&mut self, l: &ast::Expr, r: &ast::Expr, hint: Option<Ty>) -> R<((Expr, bool), (Expr, bool))> {
        let a = self.expr(l, hint)?;
        let b = self.expr(r, if a.1 { hint } else { Some(a.0.ty) })?;
        Ok(match (a.1, b.1) {
            (true, true) | (false, false) => (a, b),
            (true, false) => {
                let t = b.0.ty;
                ((self.coerce(a, t, l.span)?, false), b)
            }
            (false, true) => {
                let t = a.0.ty;
                let b = self.coerce(b, t, r.span)?;
                (a, (b, false))
            }
        })
    }

    fn expr(&mut self, e: &ast::Expr, hint: Option<Ty>) -> R<(Expr, bool)> {
        use ast::ExprKind as K;
        let span = e.span;
        let t = |kind, ty| Ok((Expr { kind, ty }, false));
        match &e.kind {
            K::Int(v) => Ok((Expr { kind: ExprKind::Int(*v), ty: Ty::U64 }, true)),
            K::Bool(b) => t(ExprKind::Bool(*b), Ty::Bool),
            K::Str(_) => Err(Diag::new(span, "strings can only be seeds or `log(...)` messages")),
            K::Name(n) => {
                if let Some(ty) = self.local(n) {
                    return t(ExprKind::Local(n.clone()), ty);
                }
                if let Some(ty) = self.g.consts.get(n) {
                    return t(ExprKind::Const(n.clone()), *ty);
                }
                if self.accts.contains_key(n) {
                    return Err(Diag::new(span, format!("`{n}` is an account")).help(format!("use `{n}.key` for its address")));
                }
                if n == "clock" {
                    return Err(Diag::new(span, "`clock` has fields").help("use clock.slot, clock.epoch or clock.unix_timestamp"));
                }
                Err(Diag::new(span, format!("unknown name `{n}`")))
            }
            K::Field(base, f) => {
                let K::Name(b) = &base.kind else {
                    return Err(Diag::new(span, "`.` reads a field of an account or of `clock`"));
                };
                if b == "clock" {
                    let (cf, ty) = match f.name.as_str() {
                        "slot" => (ClockField::Slot, Ty::U64),
                        "epoch" => (ClockField::Epoch, Ty::U64),
                        "unix_timestamp" => (ClockField::UnixTimestamp, Ty::I64),
                        _ => return Err(Diag::new(f.span, format!("`clock` has no field `{}`", f.name)).help("clock.slot, clock.epoch, clock.unix_timestamp")),
                    };
                    if !self.in_instr {
                        return Err(Diag::new(span, "`clock` can be read in instructions; pass its value to the function"));
                    }
                    self.uses_clock = true;
                    return t(ExprKind::Clock(cf), ty);
                }
                let Some(info) = self.accts.get(b).cloned() else {
                    if self.local(b).is_some() || self.g.consts.contains_key(b) {
                        return Err(Diag::new(span, format!("`{b}` is a value, not an account: it has no fields")));
                    }
                    return Err(Diag::new(base.span, format!("unknown account `{b}`")));
                };
                match f.name.as_str() {
                    "key" => {
                        if info.kind == AcctKind::FeePayer {
                            return Err(fee_payer_key(span, b));
                        }
                        t(ExprKind::Key(b.clone()), Ty::Address)
                    }
                    "lamports" => t(ExprKind::Lamports(b.clone()), Ty::U64),
                    field => {
                        let AcctKind::State(si) = info.kind else {
                            return Err(Diag::new(f.span, format!("`{b}` is not a state account: only `.key` and `.lamports` can be read")));
                        };
                        let st = &self.g.states[si];
                        let Some(fd) = st.fields.iter().find(|x| x.name == field) else {
                            return Err(Diag::new(f.span, format!("`{}` has no field `{field}`", st.name)));
                        };
                        if !self.readable.contains(b) {
                            return Err(Diag::new(span, format!("`{b}` isn't loaded yet here")).help("seeds and addresses can read fields of state accounts declared before them"));
                        }
                        t(ExprKind::Field { acct: b.clone(), field: field.to_string() }, fd.ty)
                    }
                }
            }
            K::Call(path, args) => {
                let names: Vec<&str> = path.iter().map(|p| p.name.as_str()).collect();
                match names.as_slice() {
                    ["min"] | ["max"] => {
                        if args.len() != 2 {
                            return Err(Diag::new(span, format!("`{}` takes 2 values", names[0])));
                        }
                        let (a, b) = self.pair(&args[0], &args[1], hint)?;
                        if a.1 && b.1 {
                            let (ExprKind::Int(x), ExprKind::Int(y)) = (&a.0.kind, &b.0.kind) else { unreachable!() };
                            let v = if names[0] == "min" { *x.min(y) } else { *x.max(y) };
                            return Ok((Expr { kind: ExprKind::Int(v), ty: Ty::U64 }, true));
                        }
                        if !a.0.ty.is_int() {
                            return Err(Diag::new(span, format!("`{}` compares numbers", names[0])));
                        }
                        let ty = a.0.ty;
                        let bi = if names[0] == "min" { Builtin::Min } else { Builtin::Max };
                        t(ExprKind::Builtin(bi, vec![a.0, b.0]), ty)
                    }
                    ["mul_div"] | ["mul_div_up"] => {
                        if args.len() != 3 {
                            return Err(Diag::new(span, format!("`{}(a, b, c)` takes 3 values: a * b / c", names[0])));
                        }
                        let mut xs = Vec::new();
                        for a in args {
                            xs.push(self.typed(a, Ty::U64)?);
                        }
                        let bi = if names[0] == "mul_div" { Builtin::MulDiv } else { Builtin::MulDivUp };
                        t(ExprKind::Builtin(bi, xs), Ty::U64)
                    }
                    ["sol", "transfer"] | ["pay"] | ["log"] => {
                        Err(Diag::new(span, format!("`{}(...)` is a statement, not a value", names.join("."))))
                    }
                    [f] if self.g.fns.contains_key(*f) => {
                        let (ps, ret) = self.g.fns[*f].clone();
                        if args.len() != ps.len() {
                            return Err(Diag::new(span, format!("`{f}` takes {} values, given {}", ps.len(), args.len())));
                        }
                        let mut xs = Vec::new();
                        for (a, p) in args.iter().zip(ps) {
                            xs.push(self.typed(a, p)?);
                        }
                        t(ExprKind::Call(f.to_string(), xs), ret)
                    }
                    _ => Err(Diag::new(span, format!("unknown function `{}`", names.join(".")))),
                }
            }
            K::Unary(ast::UnOp::Not, x) => {
                let x = self.boolean(x)?;
                t(ExprKind::Unary(UnOp::Not, Box::new(x)), Ty::Bool)
            }
            K::Unary(ast::UnOp::Neg, x) => {
                let v = self.expr(x, Some(Ty::I64))?;
                let v = self.coerce(v, Ty::I64, x.span).map_err(|d| d.help("only i64 values can be negative"))?;
                t(ExprKind::Unary(UnOp::Neg, Box::new(v)), Ty::I64)
            }
            K::Binary(op, l, r) => {
                use ast::BinOp::*;
                match op {
                    And | Or => {
                        let a = self.boolean(l)?;
                        let b = self.boolean(r)?;
                        t(ExprKind::Binary(*op, Box::new(a), Box::new(b)), Ty::Bool)
                    }
                    Add | Sub | Mul | Div | Rem => {
                        let (a, b) = self.pair(l, r, hint)?;
                        if a.1 && b.1 {
                            let (ExprKind::Int(x), ExprKind::Int(y)) = (&a.0.kind, &b.0.kind) else { unreachable!() };
                            let v = fold(*op, *x, *y).ok_or_else(|| Diag::new(span, "this constant arithmetic overflows or divides by zero"))?;
                            return Ok((Expr { kind: ExprKind::Int(v), ty: Ty::U64 }, true));
                        }
                        if a.0.ty != b.0.ty {
                            return Err(Diag::new(span, format!("`{}` needs two values of one type, found {} and {}", op.text(), a.0.ty.name(), b.0.ty.name()))
                                .help("convert one with `as`"));
                        }
                        if !a.0.ty.is_int() {
                            return Err(Diag::new(span, format!("`{}` works on numbers, not {}", op.text(), a.0.ty.name())));
                        }
                        let ty = a.0.ty;
                        t(ExprKind::Binary(*op, Box::new(a.0), Box::new(b.0)), ty)
                    }
                    Eq | Ne | Lt | Le | Gt | Ge => {
                        let (a, b) = self.pair(l, r, None)?;
                        let (a, b) = if a.1 && b.1 { (self.concrete(a), self.concrete(b)) } else { (a.0, b.0) };
                        let (a, b) = if a.ty != b.ty && a.ty.is_int() && b.ty.is_int() && matches!(a.kind, ExprKind::Int(_)) && matches!(b.kind, ExprKind::Int(_)) {
                            (Expr { ty: Ty::U128, ..a }, Expr { ty: Ty::U128, ..b })
                        } else {
                            (a, b)
                        };
                        if a.ty != b.ty {
                            return Err(Diag::new(span, format!("can't compare {} with {}", a.ty.name(), b.ty.name())).help("convert one with `as`"));
                        }
                        if !matches!(op, Eq | Ne) && !a.ty.is_int() {
                            return Err(Diag::new(span, format!("`{}` compares numbers; {} values can only be `==` or `!=`", op.text(), a.ty.name())));
                        }
                        t(ExprKind::Binary(*op, Box::new(a), Box::new(b)), Ty::Bool)
                    }
                }
            }
            K::Cast(x, to) => {
                let to = ty(to)?;
                let v = self.expr(x, Some(to))?;
                if v.1 {
                    return Ok((self.coerce(v, to, x.span)?, false));
                }
                let v = v.0;
                if v.ty == to {
                    return Ok((v, false));
                }
                if !v.ty.is_int() || !to.is_int() {
                    return Err(Diag::new(span, format!("can't convert {} to {}", v.ty.name(), to.name())));
                }
                t(ExprKind::Cast(Box::new(v)), to)
            }
        }
    }

    // ------------------------------------------------------------ statements

    fn block(&mut self, stmts: &[ast::Stmt]) -> R<Vec<Stmt>> {
        self.scopes.push(HashMap::new());
        let out = stmts.iter().map(|s| self.stmt(s)).collect::<R<Vec<_>>>();
        self.scopes.pop();
        out
    }

    fn account_arg(&self, e: &ast::Expr, what: &str) -> R<(String, AcctInfo)> {
        match &e.kind {
            ast::ExprKind::Name(n) if self.accts.contains_key(n) => Ok((n.clone(), self.accts[n].clone())),
            _ => Err(Diag::new(e.span, format!("{what} must be one of this instruction's accounts, by name"))),
        }
    }

    fn error_name(&self, id: &ast::Ident) -> R<String> {
        if self.g.errors.contains(&id.name) {
            Ok(id.name.clone())
        } else {
            Err(Diag::new(id.span, format!("unknown error `{}`", id.name)).help(format!("declare it: error {} \"what went wrong\"", id.name)))
        }
    }

    fn stmt(&mut self, s: &ast::Stmt) -> R<Stmt> {
        use ast::Stmt as S;
        Ok(match s {
            S::Let { name, ty: t, value } => {
                let v = match t {
                    Some(t) => {
                        let t = ty(t)?;
                        self.typed(value, t)?
                    }
                    None => {
                        let v = self.expr(value, None)?;
                        self.concrete(v)
                    }
                };
                self.declare(name, v.ty)?;
                Stmt::Let { name: name.name.clone(), ty: v.ty, value: v }
            }
            S::Assign { target, op, value, span } => match &target.kind {
                ast::ExprKind::Name(n) => {
                    if self.is_param(n) {
                        return Err(Diag::new(target.span, format!("`{n}` is a parameter and can't change")).help(format!("copy it: let x = {n}")));
                    }
                    let Some(t) = self.local(n) else {
                        if self.accts.contains_key(n) {
                            return Err(Diag::new(target.span, format!("`{n}` is an account; assign to one of its fields")));
                        }
                        return Err(Diag::new(target.span, format!("unknown name `{n}`")).help("declare it first: let name = value"));
                    };
                    if *op != ast::AssignOp::Set && !t.is_int() {
                        return Err(Diag::new(*span, "`+=`, `-=` and `*=` work on numbers"));
                    }
                    let v = self.typed(value, t)?;
                    Stmt::SetLocal { name: n.clone(), op: *op, value: v }
                }
                ast::ExprKind::Field(base, f) => {
                    let ast::ExprKind::Name(b) = &base.kind else {
                        return Err(Diag::new(target.span, "only a local or a state account's field can be assigned"));
                    };
                    let Some(info) = self.accts.get(b).cloned() else {
                        return Err(Diag::new(base.span, format!("unknown account `{b}`")));
                    };
                    match f.name.as_str() {
                        "key" => return Err(Diag::new(f.span, "an account's address can't change")),
                        "lamports" => return Err(Diag::new(f.span, "lamports move with `pay(from, to, amount)` or `sol.transfer(from, to, amount)`")),
                        _ => {}
                    }
                    let AcctKind::State(si) = info.kind else {
                        return Err(Diag::new(base.span, format!("`{b}` is not a state account: it has no fields")));
                    };
                    let st = &self.g.states[si];
                    let Some(fd) = st.fields.iter().find(|x| x.name == f.name) else {
                        return Err(Diag::new(f.span, format!("`{}` has no field `{}`", st.name, f.name)));
                    };
                    let fty = fd.ty;
                    if !info.writable {
                        return Err(Diag::new(target.span, format!("`{b}` is read-only here")).help(format!("declare it `{b}: {} mut` to change it", st.name)));
                    }
                    if *op != ast::AssignOp::Set && !fty.is_int() {
                        return Err(Diag::new(*span, "`+=`, `-=` and `*=` work on numbers"));
                    }
                    let v = self.typed(value, fty)?;
                    Stmt::SetField { acct: b.clone(), field: f.name.clone(), op: *op, value: v }
                }
                _ => return Err(Diag::new(target.span, "only a local or a state account's field can be assigned")),
            },
            S::Require { cond, error } => Stmt::Require { cond: self.boolean(cond)?, error: self.error_name(error)? },
            S::Fail { error } => Stmt::Fail { error: self.error_name(error)? },
            S::If { cond, then, els } => {
                let cond = self.boolean(cond)?;
                let then = self.block(then)?;
                let els = match els {
                    Some(b) => Some(self.block(b)?),
                    None => None,
                };
                Stmt::If { cond, then, els }
            }
            S::Emit { event, fields } => {
                if !self.in_instr {
                    return Err(Diag::new(event.span, "events are emitted by instructions, not functions"));
                }
                let Some(&ei) = self.g.event_idx.get(&event.name) else {
                    return Err(Diag::new(event.span, format!("unknown event `{}`", event.name)));
                };
                let ev = &self.g.events[ei];
                let mut given: HashMap<&str, &ast::Expr> = HashMap::new();
                for (f, v) in fields {
                    if !ev.fields.iter().any(|x| x.name == f.name) {
                        return Err(Diag::new(f.span, format!("`{}` has no field `{}`", ev.name, f.name)));
                    }
                    if given.insert(&f.name, v).is_some() {
                        return Err(Diag::new(f.span, format!("`{}` is given twice", f.name)));
                    }
                }
                let mut values = Vec::new();
                for fd in ev.fields.clone() {
                    let Some(v) = given.get(fd.name.as_str()) else {
                        return Err(Diag::new(event.span, format!("`{}` needs `{}`", ev.name, fd.name)));
                    };
                    values.push(self.typed(v, fd.ty)?);
                }
                Stmt::Emit { event: ei, values }
            }
            S::Return { value, span } => match (self.ret, value) {
                (Some(t), Some(v)) => Stmt::Return(Some(self.typed(v, t)?)),
                (Some(t), None) => return Err(Diag::new(*span, format!("this function returns a {}", t.name()))),
                (None, None) => {
                    self.uses_return = true;
                    Stmt::Return(None)
                }
                (None, Some(v)) => return Err(Diag::new(v.span, "instructions don't return values").help("emit an event to report a result")),
            },
            S::Expr(e) => {
                let ast::ExprKind::Call(path, args) = &e.kind else {
                    return Err(Diag::new(e.span, "this does nothing on its own"));
                };
                let names: Vec<&str> = path.iter().map(|p| p.name.as_str()).collect();
                match names.as_slice() {
                    ["sol", "transfer"] => {
                        if !self.in_instr {
                            return Err(Diag::new(e.span, "only instructions move lamports"));
                        }
                        if args.len() != 3 {
                            return Err(Diag::new(e.span, "sol.transfer(from, to, amount)"));
                        }
                        if !self.has_system {
                            return Err(Diag::new(e.span, "sol.transfer calls the System Program").help("add `system: program System` to the accounts"));
                        }
                        let (from, fi) = self.account_arg(&args[0], "the payer of sol.transfer")?;
                        let (to, ti) = self.account_arg(&args[1], "the receiver of sol.transfer")?;
                        let signed_by_seeds = match fi.kind {
                            AcctKind::PqSigner | AcctKind::FeePayer => false,
                            AcctKind::Any => true, // checked below: it must have seeds
                            AcctKind::State(_) => {
                                return Err(Diag::new(args[0].span, format!("`{from}` is owned by this program"))
                                    .help(format!("move its lamports with pay({from}, {to}, amount)")))
                            }
                            AcctKind::Program(_) => return Err(Diag::new(args[0].span, "a program can't pay")),
                        };
                        if signed_by_seeds && !self.seeded.contains(&from) {
                            return Err(Diag::new(args[0].span, format!("`{from}` can't sign"))
                                .help("pay from a `pq signer`, a `fee_payer`, or an `account` with `seeds(...)` (a PDA this program signs for)"));
                        }
                        if !fi.writable {
                            return Err(Diag::new(args[0].span, format!("`{from}` pays, so it must be `mut`")));
                        }
                        if !ti.writable {
                            return Err(Diag::new(args[1].span, format!("`{to}` receives, so it must be `mut`")));
                        }
                        if matches!(ti.kind, AcctKind::Program(_)) {
                            return Err(Diag::new(args[1].span, "a program account can't receive here"));
                        }
                        if self.paid {
                            self.warnings.push(
                                Diag::new(e.span, "sol.transfer after pay(...)").help(
                                    "the runtime may refuse a call after lamports moved directly (UnbalancedInstruction) unless the call lists both accounts: do the transfer first",
                                ),
                            );
                        }
                        let amount = self.typed(&args[2], Ty::U64)?;
                        Stmt::SolTransfer { from, to, amount, signed_by_seeds }
                    }
                    ["pay"] => {
                        if !self.in_instr {
                            return Err(Diag::new(e.span, "only instructions move lamports"));
                        }
                        if args.len() != 3 {
                            return Err(Diag::new(e.span, "pay(from, to, amount)"));
                        }
                        let (from, fi) = self.account_arg(&args[0], "the payer of pay(...)")?;
                        let (to, ti) = self.account_arg(&args[1], "the receiver of pay(...)")?;
                        if !matches!(fi.kind, AcctKind::State(_)) {
                            return Err(Diag::new(args[0].span, format!("pay(...) moves lamports out of a state account of this program; `{from}` isn't one"))
                                .help("for a signer or a PDA, use sol.transfer(from, to, amount)"));
                        }
                        if !fi.writable || !ti.writable {
                            let who = if !fi.writable { &from } else { &to };
                            return Err(Diag::new(e.span, format!("`{who}` must be `mut`: its lamports change")));
                        }
                        if matches!(ti.kind, AcctKind::Program(_)) {
                            return Err(Diag::new(args[1].span, "a program account can't receive here"));
                        }
                        self.paid = true;
                        let amount = self.typed(&args[2], Ty::U64)?;
                        Stmt::Pay { from, to, amount }
                    }
                    ["log"] => {
                        let [a] = args.as_slice() else {
                            return Err(Diag::new(e.span, "log(\"message\") takes one string"));
                        };
                        let ast::ExprKind::Str(s) = &a.kind else {
                            return Err(Diag::new(a.span, "log(...) takes a string literal"));
                        };
                        Stmt::Log(s.clone())
                    }
                    _ => {
                        let x = self.expr(e, None)?;
                        let _ = x;
                        return Err(Diag::new(e.span, "this value isn't used").help("store it: let x = ..."));
                    }
                }
            }
        })
    }

    fn is_param(&self, n: &str) -> bool {
        self.params.contains(n)
    }
}

fn fee_payer_key(span: Span, b: &str) -> Diag {
    Diag::new(span, format!("`{b}` is a fee_payer: its address can't be used"))
        .help("a fee payer may be an ordinary Ed25519 key, so nothing may name it: use a `pq signer` for an account whose address matters")
}

fn returns(b: &[Stmt]) -> bool {
    match b.last() {
        Some(Stmt::Return(_)) | Some(Stmt::Fail { .. }) => true,
        Some(Stmt::If { then, els: Some(e), .. }) => returns(then) && returns(e),
        _ => false,
    }
}

pub fn check(p: &ast::Program, target: Target, id: [u8; 32]) -> R<Checked> {
    name_ok(&p.name, "the program")?;
    let mut g = Globals {
        consts: HashMap::new(),
        states: Vec::new(),
        state_idx: HashMap::new(),
        events: Vec::new(),
        event_idx: HashMap::new(),
        errors: HashSet::new(),
        fns: HashMap::new(),
    };
    let mut seen: HashMap<String, Span> = HashMap::new();
    let mut unique = |id: &ast::Ident| -> R<()> {
        if let Some(s) = seen.insert(id.name.clone(), id.span) {
            return Err(Diag::new(id.span, format!("`{}` is defined twice (first at line {})", id.name, s.line)));
        }
        Ok(())
    };
    let mut consts = Vec::new();
    let mut errors = Vec::new();

    // Pass 1: declarations.
    for item in &p.items {
        match item {
            ast::Item::Const(c) => {
                name_ok(&c.name, "a constant")?;
                unique(&c.name)?;
                let t = ty(&c.ty)?;
                let value = match (&c.value.kind, t) {
                    (ast::ExprKind::Int(v), t) if t.is_int() => {
                        if *v > t.max() {
                            return Err(Diag::new(c.value.span, format!("{v} doesn't fit in {}", t.name())));
                        }
                        Lit::Int(*v)
                    }
                    (ast::ExprKind::Bool(b), Ty::Bool) => Lit::Bool(*b),
                    (ast::ExprKind::Str(s), Ty::Address) => Lit::Address(
                        b58::address(s).ok_or_else(|| Diag::new(c.value.span, format!("`{s}` is not a base58 address")))?,
                    ),
                    _ => {
                        return Err(Diag::new(c.value.span, format!("a {} constant is a literal value", t.name()))
                            .help("numbers: 100 or 1_000; bool: true; address: \"Base58...\""))
                    }
                };
                g.consts.insert(c.name.name.clone(), t);
                consts.push(Const { name: c.name.name.clone(), docs: c.docs.clone(), ty: t, value });
            }
            ast::Item::State(s) | ast::Item::Event(s) => {
                let is_state = matches!(item, ast::Item::State(_));
                name_ok(&s.name, if is_state { "a state" } else { "an event" })?;
                unique(&s.name)?;
                let mut fields = Vec::new();
                let mut offset = 8;
                let mut names = HashSet::new();
                for f in &s.fields {
                    name_ok(&f.name, "a field")?;
                    if !names.insert(&f.name.name) {
                        return Err(Diag::new(f.name.span, format!("`{}` is listed twice", f.name.name)));
                    }
                    let t = ty(&f.ty)?;
                    if is_state && f.name.name == "bump" && t != Ty::U8 {
                        return Err(Diag::new(f.ty.span, "`bump` holds the PDA bump: make it `u8`"));
                    }
                    fields.push(FieldDef { name: f.name.name.clone(), docs: f.docs.clone(), ty: t, offset });
                    offset += t.size();
                }
                if is_state {
                    let has_bump = fields.iter().any(|f| f.name == "bump");
                    g.state_idx.insert(s.name.name.clone(), g.states.len());
                    g.states.push(State {
                        name: s.name.name.clone(),
                        docs: s.docs.clone(),
                        discriminator: discriminator("account", &s.name.name),
                        len: offset,
                        has_bump,
                        fields,
                    });
                } else {
                    g.event_idx.insert(s.name.name.clone(), g.events.len());
                    g.events.push(Event {
                        name: s.name.name.clone(),
                        docs: s.docs.clone(),
                        discriminator: discriminator("event", &s.name.name),
                        len: offset,
                        fields,
                    });
                }
            }
            ast::Item::Error(e) => {
                name_ok(&e.name, "an error")?;
                unique(&e.name)?;
                g.errors.insert(e.name.name.clone());
                errors.push(ErrorItem {
                    name: e.name.name.clone(),
                    docs: e.docs.clone(),
                    code: 6000 + errors.len() as u32,
                    message: e.message.clone(),
                });
            }
            ast::Item::Fn(f) => {
                name_ok(&f.name, "a function")?;
                unique(&f.name)?;
                let ps = f.params.iter().map(|p| ty(&p.ty)).collect::<R<Vec<_>>>()?;
                g.fns.insert(f.name.name.clone(), (ps, ty(&f.ret)?));
            }
            ast::Item::Instruction(i) => {
                name_ok(&i.name, "an instruction")?;
                unique(&i.name)?;
            }
        }
    }

    // Pass 2: bodies.
    let mut fns = Vec::new();
    let mut instructions = Vec::new();
    let mut warnings = Vec::new();
    let mut tags: HashMap<u8, String> = HashMap::new();
    let mut next_tag: u16 = 0;
    for item in &p.items {
        match item {
            ast::Item::Fn(f) => {
                let mut b = Body::new(&g);
                let mut params = Vec::new();
                for prm in &f.params {
                    let t = ty(&prm.ty)?;
                    b.declare(&prm.name, t)?;
                    b.params.insert(prm.name.name.clone());
                    params.push((prm.name.name.clone(), t));
                }
                b.ret = Some(ty(&f.ret)?);
                let body = b.block(&f.body)?;
                if !returns(&body) {
                    return Err(Diag::new(f.name.span, format!("`{}` must end with `return`", f.name.name))
                        .help("every path through a function returns a value (or fails)"));
                }
                warnings.extend(b.warnings);
                fns.push(Func { name: f.name.name.clone(), docs: f.docs.clone(), params, ret: b.ret.unwrap(), body });
            }
            ast::Item::Instruction(i) => {
                let tag = match i.tag {
                    Some((v, span)) => {
                        if v > 255 {
                            return Err(Diag::new(span, "instruction tags are 0 to 255"));
                        }
                        v as u8
                    }
                    None => {
                        while next_tag <= 255 && tags.contains_key(&(next_tag as u8)) {
                            next_tag += 1;
                        }
                        if next_tag > 255 {
                            return Err(Diag::new(i.name.span, "more than 256 instructions"));
                        }
                        next_tag as u8
                    }
                };
                if let Some(other) = tags.insert(tag, i.name.name.clone()) {
                    return Err(Diag::new(i.name.span, format!("tag {tag} is already `{other}`'s")));
                }
                let (instr, w) = check_instr(&g, i, tag, target)?;
                warnings.extend(w);
                instructions.push(instr);
            }
            _ => {}
        }
    }
    if instructions.is_empty() {
        return Err(Diag::new(p.name.span, "this program has no instructions"));
    }

    Ok(Checked {
        program: Program {
            name: p.name.name.clone(),
            docs: p.docs.clone(),
            id,
            target,
            consts,
            states: g.states,
            events: g.events,
            errors,
            fns,
            instructions,
        },
        warnings,
    })
}

fn check_instr(g: &Globals, i: &ast::InstrDef, tag: u8, target: Target) -> R<(Instr, Vec<Diag>)> {
    let mut b = Body::new(g);
    b.in_instr = true;

    // Parameters.
    let mut params = Vec::new();
    for prm in &i.params {
        let t = ty(&prm.ty)?;
        b.declare(&prm.name, t)?;
        b.params.insert(prm.name.name.clone());
        params.push((prm.name.name.clone(), t));
    }

    // Accounts, first pass: names, kinds, modifiers allowed.
    let mut accounts: Vec<Acct> = Vec::new();
    for d in &i.accounts {
        name_ok(&d.name, "an account")?;
        let n = &d.name.name;
        if crate::parser::MODIFIERS.contains(&n.as_str()) {
            return Err(Diag::new(d.name.span, format!("`{n}` is a modifier word and can't name an account")));
        }
        if b.accts.contains_key(n) || b.local(n).is_some() || g.consts.contains_key(n) {
            return Err(Diag::new(d.name.span, format!("`{n}` is already defined here")));
        }
        let kind = match &d.kind {
            AccountKind::PqSigner => AcctKind::PqSigner,
            AccountKind::FeePayer => AcctKind::FeePayer,
            AccountKind::PlainSigner => {
                return Err(Diag::new(d.kind_span, "BunkerLang has no plain `signer`").help(
                    "write `pq signer` for an account that authorizes anything, or `fee_payer` for one that only pays fees and rent",
                ))
            }
            AccountKind::Any => AcctKind::Any,
            AccountKind::Program(p) => AcctKind::Program(ProgramName::parse(&p.name).ok_or_else(|| {
                Diag::new(p.span, format!("unknown program `{}`", p.name)).help("programs: System, Token, Token2022, AssociatedToken, Memo")
            })?),
            AccountKind::State(s) => AcctKind::State(*g.state_idx.get(&s.name).ok_or_else(|| {
                Diag::new(s.span, format!("unknown account kind `{}`", s.name))
                    .help("kinds: `pq signer`, `fee_payer`, `account`, `program <Name>`, or a `state` type of this program")
            })?),
        };
        let allowed: &[&str] = match kind {
            AcctKind::PqSigner => &["mut"],
            AcctKind::FeePayer => &["mut"],
            AcctKind::Any => &["mut", "seeds", "address"],
            AcctKind::Program(_) => &[],
            AcctKind::State(_) => &["mut", "init", "seeds", "has_one", "payer"],
        };
        let mut seen = HashSet::new();
        for m in &d.mods {
            if !allowed.contains(&m.word()) {
                let what = match kind {
                    AcctKind::PqSigner => "a pq signer",
                    AcctKind::FeePayer => "a fee_payer",
                    AcctKind::Any => "an `account`",
                    AcctKind::Program(_) => "a program",
                    AcctKind::State(_) => "a state account",
                };
                return Err(Diag::new(m.span(), format!("{what} can't be `{}`", m.word())));
            }
            if m.word() != "has_one" && !seen.insert(m.word()) {
                return Err(Diag::new(m.span(), format!("`{}` is given twice", m.word())));
            }
        }
        let has = |w: &str| d.mods.iter().any(|m| m.word() == w);
        let init = has("init");
        if init && !has("seeds") {
            return Err(Diag::new(d.name.span, format!("`{n}` is created here, so it needs `seeds(...)`"))
                .help("BunkerLang creates only program addresses (PDAs): no keypair, so no Ed25519 key, is needed"));
        }
        if init && !has("payer") {
            return Err(Diag::new(d.name.span, format!("say who pays the rent for `{n}`: payer(<account>)")));
        }
        if has("payer") && !init {
            return Err(Diag::new(d.name.span, "`payer(...)` goes with `init`"));
        }
        if init && has("has_one") {
            return Err(Diag::new(d.name.span, "`has_one` checks existing state; `init` creates it"));
        }
        let writable = has("mut") || init || kind == AcctKind::FeePayer;
        if kind == AcctKind::Program(ProgramName::System) {
            b.has_system = true;
        }
        b.accts.insert(n.clone(), AcctInfo { kind, writable });
        accounts.push(Acct {
            name: n.clone(),
            docs: d.docs.clone(),
            kind,
            writable,
            init,
            seeds: None,
            has_one: Vec::new(),
            payer: None,
            address: None,
        });
    }
    if target == Target::Mainnet {
        for a in accounts.iter().filter(|a| a.kind == AcctKind::PqSigner) {
            let v = format!("{}_vector", a.name);
            if b.accts.contains_key(&v) || b.local(&v).is_some() {
                return Err(Diag::new(i.name.span, format!("`{v}` is the name of `{}`'s Vector account on mainnet", a.name)));
            }
        }
    }

    // Accounts, second pass: seeds, has_one, payer, address. Seeds may read fields only of state
    // accounts declared earlier (those are loaded first).
    for (k, d) in i.accounts.iter().enumerate() {
        for m in &d.mods {
            match m {
                Modifier::Seeds(parts, span) => {
                    if parts.is_empty() || parts.len() > 15 {
                        return Err(Diag::new(*span, "seeds(...) takes 1 to 15 parts"));
                    }
                    let mut out = Vec::new();
                    for p in parts {
                        out.push(match &p.kind {
                            ast::ExprKind::Str(s) => {
                                if s.len() > 32 {
                                    return Err(Diag::new(p.span, "a seed is at most 32 bytes"));
                                }
                                SeedPart::Bytes(s.as_bytes().to_vec())
                            }
                            ast::ExprKind::Name(n) if b.accts.contains_key(n) => {
                                if n == &d.name.name {
                                    return Err(Diag::new(p.span, "an account's seeds can't include itself"));
                                }
                                if b.accts[n].kind == AcctKind::FeePayer {
                                    return Err(fee_payer_key(p.span, n));
                                }
                                SeedPart::Key(n.clone())
                            }
                            _ => {
                                let v = b.expr(p, None)?;
                                let v = b.concrete(v);
                                SeedPart::Value(v)
                            }
                        });
                    }
                    accounts[k].seeds = Some(out);
                    b.seeded.insert(d.name.name.clone());
                }
                Modifier::HasOne(f, span) => {
                    let AcctKind::State(si) = accounts[k].kind else { unreachable!() };
                    let st = &g.states[si];
                    let Some(fd) = st.fields.iter().find(|x| x.name == f.name) else {
                        return Err(Diag::new(f.span, format!("`{}` has no field `{}`", st.name, f.name)));
                    };
                    if fd.ty != Ty::Address {
                        return Err(Diag::new(f.span, format!("has_one({}) needs an address field; `{}` is {}", f.name, f.name, fd.ty.name())));
                    }
                    let Some(other) = b.accts.get(&f.name) else {
                        return Err(Diag::new(*span, format!("has_one({}) checks the account named `{}`: add it to the accounts", f.name, f.name)));
                    };
                    if other.kind == AcctKind::FeePayer {
                        return Err(fee_payer_key(*span, &f.name));
                    }
                    accounts[k].has_one.push(f.name.clone());
                }
                Modifier::Payer(p, _) => {
                    let Some(pi) = b.accts.get(&p.name) else {
                        return Err(Diag::new(p.span, format!("unknown account `{}`", p.name)));
                    };
                    match pi.kind {
                        AcctKind::FeePayer => {}
                        AcctKind::PqSigner if pi.writable => {}
                        AcctKind::PqSigner => return Err(Diag::new(p.span, format!("`{}` pays, so it must be `mut`", p.name))),
                        _ => return Err(Diag::new(p.span, "the payer must be a `pq signer` or a `fee_payer`")),
                    }
                    if !b.has_system {
                        return Err(Diag::new(p.span, "creating an account calls the System Program").help("add `system: program System` to the accounts"));
                    }
                    accounts[k].payer = Some(p.name.clone());
                }
                Modifier::Address(e, _) => {
                    let v = b.typed(e, Ty::Address)?;
                    accounts[k].address = Some(v);
                }
                Modifier::Mut(_) | Modifier::Init(_) => {}
            }
        }
        if let AcctKind::State(si) = accounts[k].kind {
            let _ = si;
            b.readable.insert(d.name.name.clone());
        }
    }

    let body = b.block(&i.body)?;
    Ok((
        Instr {
            name: i.name.name.clone(),
            docs: i.docs.clone(),
            tag,
            params,
            accounts,
            body,
            uses_clock: b.uses_clock,
            uses_return: b.uses_return,
        },
        b.warnings,
    ))
}
