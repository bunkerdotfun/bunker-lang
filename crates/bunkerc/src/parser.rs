//! A recursive-descent parser. See LANGUAGE.md for the grammar.

use crate::ast::*;
use crate::diag::{Diag, Span};
use crate::lexer::{Tok, Token};

/// Words that start a modifier after an account's kind.
pub const MODIFIERS: [&str; 6] = ["mut", "init", "seeds", "has_one", "payer", "address"];

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
}

type R<T> = Result<T, Diag>;

impl Parser {
    pub fn new(toks: Vec<Token>) -> Self {
        Self { toks, pos: 0 }
    }

    // ------------------------------------------------------------ token helpers

    /// Index of the next token that isn't a doc comment.
    fn at(&self) -> usize {
        let mut i = self.pos;
        while matches!(self.toks[i].tok, Tok::Doc(_)) {
            i += 1;
        }
        i
    }
    fn peek(&self) -> &Tok {
        &self.toks[self.at()].tok
    }
    fn peek2(&self) -> &Tok {
        let mut i = self.at() + 1;
        while i < self.toks.len() && matches!(self.toks[i].tok, Tok::Doc(_)) {
            i += 1;
        }
        &self.toks[i.min(self.toks.len() - 1)].tok
    }
    fn span(&self) -> Span {
        self.toks[self.at()].span
    }
    fn bump(&mut self) -> Token {
        let i = self.at();
        self.pos = (i + 1).min(self.toks.len() - 1);
        self.toks[i].clone()
    }
    fn docs(&mut self) -> Vec<String> {
        let mut d = Vec::new();
        while let Tok::Doc(s) = &self.toks[self.pos].tok {
            d.push(s.clone());
            self.pos += 1;
        }
        d
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sym(x) if *x == s)
    }
    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Ident(x) if x == w)
    }
    fn eat_sym(&mut self, s: &str) -> bool {
        if self.is_sym(s) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn expect_sym(&mut self, s: &str) -> R<Span> {
        if self.is_sym(s) {
            Ok(self.bump().span)
        } else {
            Err(self.unexpected(&format!("`{s}`")))
        }
    }
    fn expect_word(&mut self, w: &str) -> R<Span> {
        if self.is_word(w) {
            Ok(self.bump().span)
        } else {
            Err(self.unexpected(&format!("`{w}`")))
        }
    }
    fn ident(&mut self, what: &str) -> R<Ident> {
        match self.peek().clone() {
            Tok::Ident(name) => {
                let span = self.bump().span;
                Ok(Ident { name, span })
            }
            _ => Err(self.unexpected(what)),
        }
    }
    fn unexpected(&self, wanted: &str) -> Diag {
        let found = match self.peek() {
            Tok::Ident(s) => format!("`{s}`"),
            Tok::Int(v) => format!("the number {v}"),
            Tok::Str(_) => "a string".into(),
            Tok::Sym(s) => format!("`{s}`"),
            Tok::Doc(_) => "a doc comment".into(),
            Tok::Eof => "the end of the file".into(),
        };
        Diag::new(self.span(), format!("expected {wanted}, found {found}"))
    }

    // ------------------------------------------------------------ items

    pub fn program(&mut self) -> R<Program> {
        let docs = self.docs();
        self.expect_word("program").map_err(|d| d.help("a .bunker file starts with `program <name>`"))?;
        let name = self.ident("the program's name")?;
        let id = if self.is_word("id") {
            self.bump();
            match self.peek().clone() {
                Tok::Str(s) => {
                    let span = self.bump().span;
                    Some((s, span))
                }
                _ => return Err(self.unexpected("the program address, as a string")),
            }
        } else {
            None
        };
        let mut items = Vec::new();
        loop {
            let docs = self.docs();
            if matches!(self.peek(), Tok::Eof) {
                break;
            }
            let word = match self.peek() {
                Tok::Ident(w) => w.clone(),
                _ => return Err(self.unexpected("an item (`const`, `state`, `event`, `error`, `instruction` or `fn`)")),
            };
            let item = match word.as_str() {
                "const" => Item::Const(self.const_def(docs)?),
                "state" => Item::State(self.struct_def(docs)?),
                "event" => Item::Event(self.struct_def(docs)?),
                "error" => Item::Error(self.error_def(docs)?),
                "instruction" => Item::Instruction(self.instruction(docs)?),
                "fn" => Item::Fn(self.fn_def(docs)?),
                _ => return Err(self.unexpected("an item (`const`, `state`, `event`, `error`, `instruction` or `fn`)")),
            };
            items.push(item);
        }
        Ok(Program { docs, name, id, items })
    }

    fn ty(&mut self) -> R<TypeRef> {
        let id = self.ident("a type")?;
        Ok(TypeRef { name: id.name, span: id.span })
    }

    fn const_def(&mut self, docs: Vec<String>) -> R<ConstDef> {
        self.bump();
        let name = self.ident("the constant's name")?;
        self.expect_sym(":").map_err(|d| d.help("constants have a type: `const MAX: u64 = 100`"))?;
        let ty = self.ty()?;
        self.expect_sym("=")?;
        let value = self.expr()?;
        self.eat_sym(";");
        Ok(ConstDef { docs, name, ty, value })
    }

    fn struct_def(&mut self, docs: Vec<String>) -> R<StructDef> {
        self.bump();
        let name = self.ident("a name")?;
        self.expect_sym("{")?;
        let mut fields = Vec::new();
        loop {
            let docs = self.docs();
            if self.eat_sym("}") {
                break;
            }
            let fname = self.ident("a field name or `}`")?;
            self.expect_sym(":")?;
            let ty = self.ty()?;
            self.eat_sym(",");
            fields.push(Field { docs, name: fname, ty });
        }
        Ok(StructDef { docs, name, fields })
    }

    fn error_def(&mut self, docs: Vec<String>) -> R<ErrorDef> {
        self.bump();
        let name = self.ident("the error's name")?;
        let message = if let Tok::Str(s) = self.peek().clone() {
            self.bump();
            Some(s)
        } else {
            None
        };
        Ok(ErrorDef { docs, name, message })
    }

    fn params(&mut self) -> R<Vec<Param>> {
        self.expect_sym("(")?;
        let mut ps = Vec::new();
        while !self.eat_sym(")") {
            let name = self.ident("a parameter name or `)`")?;
            self.expect_sym(":")?;
            let ty = self.ty()?;
            ps.push(Param { name, ty });
            if !self.eat_sym(",") {
                self.expect_sym(")")?;
                break;
            }
        }
        Ok(ps)
    }

    fn fn_def(&mut self, docs: Vec<String>) -> R<FnDef> {
        self.bump();
        let name = self.ident("the function's name")?;
        let params = self.params()?;
        self.expect_sym("->").map_err(|d| d.help("functions return a value: `fn fee(x: u64) -> u64 { ... }`"))?;
        let ret = self.ty()?;
        let body = self.block()?;
        Ok(FnDef { docs, name, params, ret, body })
    }

    fn instruction(&mut self, docs: Vec<String>) -> R<InstrDef> {
        self.bump();
        let name = self.ident("the instruction's name")?;
        let tag = if self.eat_sym("@") {
            match self.peek().clone() {
                Tok::Int(v) => {
                    let s = self.bump().span;
                    Some((v, s))
                }
                _ => return Err(self.unexpected("the instruction's tag number")),
            }
        } else {
            None
        };
        let params = if self.is_sym("(") { self.params()? } else { Vec::new() };
        let mut accounts = Vec::new();
        loop {
            let docs = self.docs();
            if self.is_sym("{") {
                break;
            }
            accounts.push(self.account(docs)?);
        }
        let body = self.block()?;
        Ok(InstrDef { docs, name, tag, params, accounts, body })
    }

    fn account(&mut self, docs: Vec<String>) -> R<AccountDecl> {
        let name = self.ident("an account (`name: kind`) or the instruction's body `{`")?;
        self.expect_sym(":")?;
        let kind_span = self.span();
        let word = self.ident("the account's kind (`pq signer`, `fee_payer`, `account`, `program ...` or a state type)")?;
        let kind = match word.name.as_str() {
            "pq" => {
                self.expect_word("signer")?;
                AccountKind::PqSigner
            }
            "signer" => AccountKind::PlainSigner,
            "fee_payer" => AccountKind::FeePayer,
            "account" => AccountKind::Any,
            "program" => AccountKind::Program(self.ident("a program name (System, Token, Token2022, AssociatedToken, Memo)")?),
            _ => AccountKind::State(word),
        };
        let mut mods = Vec::new();
        loop {
            let span = self.span();
            let w = match self.peek() {
                Tok::Ident(w) if MODIFIERS.contains(&w.as_str()) => w.clone(),
                _ => break,
            };
            // `address` and the others with arguments are modifiers only when `(` follows.
            if !matches!(w.as_str(), "mut" | "init") && !matches!(self.peek2(), Tok::Sym("(")) {
                break;
            }
            self.bump();
            mods.push(match w.as_str() {
                "mut" => Modifier::Mut(span),
                "init" => Modifier::Init(span),
                "seeds" => {
                    self.expect_sym("(")?;
                    let mut parts = Vec::new();
                    while !self.eat_sym(")") {
                        parts.push(self.expr()?);
                        if !self.eat_sym(",") {
                            self.expect_sym(")")?;
                            break;
                        }
                    }
                    Modifier::Seeds(parts, span)
                }
                "has_one" => {
                    self.expect_sym("(")?;
                    let f = self.ident("a field name")?;
                    self.expect_sym(")")?;
                    Modifier::HasOne(f, span)
                }
                "payer" => {
                    self.expect_sym("(")?;
                    let p = self.ident("the paying account")?;
                    self.expect_sym(")")?;
                    Modifier::Payer(p, span)
                }
                _ => {
                    self.expect_sym("(")?;
                    let e = self.expr()?;
                    self.expect_sym(")")?;
                    Modifier::Address(e, span)
                }
            });
        }
        self.eat_sym(",");
        Ok(AccountDecl { docs, name, kind, kind_span, mods })
    }

    // ------------------------------------------------------------ statements

    fn block(&mut self) -> R<Block> {
        self.expect_sym("{")?;
        let mut stmts = Vec::new();
        while !self.eat_sym("}") {
            if matches!(self.peek(), Tok::Eof) {
                return Err(self.unexpected("`}`"));
            }
            stmts.push(self.stmt()?);
            self.eat_sym(";");
        }
        Ok(stmts)
    }

    fn stmt(&mut self) -> R<Stmt> {
        let span = self.span();
        if let Tok::Ident(w) = self.peek().clone() {
            match w.as_str() {
                "let" => {
                    self.bump();
                    let name = self.ident("a name")?;
                    let ty = if self.eat_sym(":") { Some(self.ty()?) } else { None };
                    self.expect_sym("=")?;
                    let value = self.expr()?;
                    return Ok(Stmt::Let { name, ty, value });
                }
                "require" => {
                    self.bump();
                    let cond = self.expr()?;
                    self.expect_word("else").map_err(|d| d.help("write `require <condition> else <ErrorName>`"))?;
                    let error = self.ident("an error name")?;
                    return Ok(Stmt::Require { cond, error });
                }
                "fail" => {
                    self.bump();
                    let error = self.ident("an error name")?;
                    return Ok(Stmt::Fail { error });
                }
                "if" => return self.if_stmt(),
                "emit" => {
                    self.bump();
                    let event = self.ident("an event name")?;
                    self.expect_sym("{")?;
                    let mut fields = Vec::new();
                    while !self.eat_sym("}") {
                        let f = self.ident("a field name")?;
                        let value = if self.eat_sym(":") {
                            self.expr()?
                        } else {
                            Expr { kind: ExprKind::Name(f.name.clone()), span: f.span }
                        };
                        fields.push((f, value));
                        if !self.eat_sym(",") {
                            self.expect_sym("}")?;
                            break;
                        }
                    }
                    return Ok(Stmt::Emit { event, fields });
                }
                "return" => {
                    self.bump();
                    let value = if self.is_sym("}") || self.is_sym(";") { None } else { Some(self.expr()?) };
                    return Ok(Stmt::Return { value, span });
                }
                _ => {}
            }
        }
        let e = self.expr()?;
        let op = if self.is_sym("=") {
            Some(AssignOp::Set)
        } else if self.is_sym("+=") {
            Some(AssignOp::Add)
        } else if self.is_sym("-=") {
            Some(AssignOp::Sub)
        } else if self.is_sym("*=") {
            Some(AssignOp::Mul)
        } else {
            None
        };
        if let Some(op) = op {
            let span = self.bump().span;
            let value = self.expr()?;
            return Ok(Stmt::Assign { target: e, op, value, span });
        }
        Ok(Stmt::Expr(e))
    }

    fn if_stmt(&mut self) -> R<Stmt> {
        self.bump();
        let cond = self.expr()?;
        let then = self.block()?;
        let els = if self.is_word("else") {
            self.bump();
            if self.is_word("if") {
                Some(vec![self.if_stmt()?])
            } else {
                Some(self.block()?)
            }
        } else {
            None
        };
        Ok(Stmt::If { cond, then, els })
    }

    // ------------------------------------------------------------ expressions

    pub fn expr(&mut self) -> R<Expr> {
        self.or()
    }

    fn bin(&mut self, ops: &[(&str, BinOp)], next: fn(&mut Self) -> R<Expr>) -> R<Expr> {
        let mut l = next(self)?;
        'outer: loop {
            for (s, op) in ops {
                if self.is_sym(s) {
                    let span = self.bump().span;
                    let r = next(self)?;
                    l = Expr { kind: ExprKind::Binary(*op, Box::new(l), Box::new(r)), span };
                    continue 'outer;
                }
            }
            return Ok(l);
        }
    }

    fn or(&mut self) -> R<Expr> {
        self.bin(&[("||", BinOp::Or)], Self::and)
    }
    fn and(&mut self) -> R<Expr> {
        self.bin(&[("&&", BinOp::And)], Self::cmp)
    }
    fn cmp(&mut self) -> R<Expr> {
        let l = self.add()?;
        const OPS: [(&str, BinOp); 6] =
            [("==", BinOp::Eq), ("!=", BinOp::Ne), ("<=", BinOp::Le), (">=", BinOp::Ge), ("<", BinOp::Lt), (">", BinOp::Gt)];
        for (s, op) in OPS {
            if self.is_sym(s) {
                let span = self.bump().span;
                let r = self.add()?;
                if OPS.iter().any(|(s, _)| self.is_sym(s)) {
                    return Err(Diag::new(self.span(), "comparisons can't be chained").help("join them with `&&`"));
                }
                return Ok(Expr { kind: ExprKind::Binary(op, Box::new(l), Box::new(r)), span });
            }
        }
        Ok(l)
    }
    fn add(&mut self) -> R<Expr> {
        self.bin(&[("+", BinOp::Add), ("-", BinOp::Sub)], Self::mul)
    }
    fn mul(&mut self) -> R<Expr> {
        self.bin(&[("*", BinOp::Mul), ("/", BinOp::Div), ("%", BinOp::Rem)], Self::unary)
    }
    fn unary(&mut self) -> R<Expr> {
        let span = self.span();
        if self.eat_sym("!") {
            let e = self.unary()?;
            return Ok(Expr { kind: ExprKind::Unary(UnOp::Not, Box::new(e)), span });
        }
        if self.eat_sym("-") {
            let e = self.unary()?;
            return Ok(Expr { kind: ExprKind::Unary(UnOp::Neg, Box::new(e)), span });
        }
        let mut e = self.postfix()?;
        while self.is_word("as") {
            let span = self.bump().span;
            let ty = self.ty()?;
            e = Expr { kind: ExprKind::Cast(Box::new(e), ty), span };
        }
        Ok(e)
    }
    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        loop {
            if self.is_sym(".") {
                self.bump();
                let f = self.ident("a field name")?;
                let span = e.span;
                e = Expr { kind: ExprKind::Field(Box::new(e), f), span };
            } else if self.is_sym("(") {
                let span = e.span;
                let path = path_of(&e).ok_or_else(|| Diag::new(span, "only named functions can be called"))?;
                self.bump();
                let mut args = Vec::new();
                while !self.eat_sym(")") {
                    args.push(self.expr()?);
                    if !self.eat_sym(",") {
                        self.expect_sym(")")?;
                        break;
                    }
                }
                e = Expr { kind: ExprKind::Call(path, args), span };
            } else {
                return Ok(e);
            }
        }
    }
    fn primary(&mut self) -> R<Expr> {
        let span = self.span();
        let kind = match self.peek().clone() {
            Tok::Int(v) => {
                self.bump();
                ExprKind::Int(v)
            }
            Tok::Str(s) => {
                self.bump();
                ExprKind::Str(s)
            }
            Tok::Ident(w) if w == "true" || w == "false" => {
                self.bump();
                ExprKind::Bool(w == "true")
            }
            Tok::Ident(w) => {
                self.bump();
                ExprKind::Name(w)
            }
            Tok::Sym("(") => {
                self.bump();
                let e = self.expr()?;
                self.expect_sym(")")?;
                return Ok(e);
            }
            _ => return Err(self.unexpected("a value")),
        };
        Ok(Expr { kind, span })
    }
}

/// `a.b.c` as a call path.
fn path_of(e: &Expr) -> Option<Vec<Ident>> {
    match &e.kind {
        ExprKind::Name(n) => Some(vec![Ident { name: n.clone(), span: e.span }]),
        ExprKind::Field(base, f) => {
            let mut p = path_of(base)?;
            p.push(f.clone());
            Some(p)
        }
        _ => None,
    }
}
