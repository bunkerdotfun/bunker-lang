//! The checked program: every name resolved, every expression typed, every account's checks
//! decided. `codegen` writes Rust from this and `idl` writes the interface.

pub use crate::ast::{AssignOp, BinOp, UnOp};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Solana edgenet: `pq signer` = SIMD-0759 ML-DSA-44 typed signer, with a 33-byte proof.
    Edgenet,
    /// Solana mainnet: `pq signer` = dev wallet of a Bunker PQ vault (Vector account follows it).
    Mainnet,
}

impl Target {
    pub fn name(self) -> &'static str {
        match self {
            Target::Edgenet => "edgenet",
            Target::Mainnet => "mainnet",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    U8,
    U16,
    U32,
    U64,
    U128,
    I64,
    Bool,
    Address,
}

impl Ty {
    pub fn parse(s: &str) -> Option<Ty> {
        Some(match s {
            "u8" => Ty::U8,
            "u16" => Ty::U16,
            "u32" => Ty::U32,
            "u64" => Ty::U64,
            "u128" => Ty::U128,
            "i64" => Ty::I64,
            "bool" => Ty::Bool,
            "address" => Ty::Address,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Ty::U8 => "u8",
            Ty::U16 => "u16",
            Ty::U32 => "u32",
            Ty::U64 => "u64",
            Ty::U128 => "u128",
            Ty::I64 => "i64",
            Ty::Bool => "bool",
            Ty::Address => "address",
        }
    }
    pub fn rust(self) -> &'static str {
        match self {
            Ty::Address => "Address",
            t => t.name(),
        }
    }
    pub fn size(self) -> usize {
        match self {
            Ty::U8 | Ty::Bool => 1,
            Ty::U16 => 2,
            Ty::U32 => 4,
            Ty::U64 | Ty::I64 => 8,
            Ty::U128 => 16,
            Ty::Address => 32,
        }
    }
    pub fn is_int(self) -> bool {
        !matches!(self, Ty::Bool | Ty::Address)
    }
    /// The range of an integer type, as (min, max) with min ≤ 0.
    pub fn max(self) -> u128 {
        match self {
            Ty::U8 => u8::MAX as u128,
            Ty::U16 => u16::MAX as u128,
            Ty::U32 => u32::MAX as u128,
            Ty::U64 => u64::MAX as u128,
            Ty::U128 => u128::MAX,
            Ty::I64 => i64::MAX as u128,
            _ => 0,
        }
    }
    /// Whether every value of `self` fits in `to` (a cast that can't fail).
    pub fn fits_in(self, to: Ty) -> bool {
        match (self, to) {
            (a, b) if a == b => true,
            (Ty::I64, _) | (_, Ty::Bool) | (_, Ty::Address) | (Ty::Bool, _) | (Ty::Address, _) => false,
            (a, Ty::I64) => a.size() < 8,
            (a, b) => a.size() <= b.size(),
        }
    }
    /// The Reader/Writer method for this type.
    pub fn rw(self) -> &'static str {
        self.name()
    }
}

#[derive(Clone, Debug)]
pub struct Program {
    pub name: String,
    pub docs: Vec<String>,
    pub id: [u8; 32],
    pub target: Target,
    pub consts: Vec<Const>,
    pub states: Vec<State>,
    pub events: Vec<Event>,
    pub errors: Vec<ErrorItem>,
    pub fns: Vec<Func>,
    pub instructions: Vec<Instr>,
}

#[derive(Clone, Debug)]
pub struct Const {
    pub name: String,
    pub docs: Vec<String>,
    pub ty: Ty,
    pub value: Lit,
}

#[derive(Clone, Debug)]
pub enum Lit {
    Int(u128),
    Bool(bool),
    Address([u8; 32]),
}

#[derive(Clone, Debug)]
pub struct FieldDef {
    pub name: String,
    pub docs: Vec<String>,
    pub ty: Ty,
    /// Byte offset in the account (after the 8-byte discriminator) or event (after its tag).
    pub offset: usize,
}

#[derive(Clone, Debug)]
pub struct State {
    pub name: String,
    pub docs: Vec<String>,
    pub fields: Vec<FieldDef>,
    pub discriminator: [u8; 8],
    /// Account size: 8 + fields.
    pub len: usize,
    /// It has a `bump: u8` field, which `init` fills in and `seeds(...)` checks use.
    pub has_bump: bool,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub name: String,
    pub docs: Vec<String>,
    pub fields: Vec<FieldDef>,
    pub discriminator: [u8; 8],
    pub len: usize,
}

#[derive(Clone, Debug)]
pub struct ErrorItem {
    pub name: String,
    pub docs: Vec<String>,
    pub code: u32,
    pub message: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Func {
    pub name: String,
    pub docs: Vec<String>,
    pub params: Vec<(String, Ty)>,
    pub ret: Ty,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramName {
    System,
    Token,
    Token2022,
    AssociatedToken,
    Memo,
}

impl ProgramName {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "System" => ProgramName::System,
            "Token" => ProgramName::Token,
            "Token2022" => ProgramName::Token2022,
            "AssociatedToken" => ProgramName::AssociatedToken,
            "Memo" => ProgramName::Memo,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            ProgramName::System => "System",
            ProgramName::Token => "Token",
            ProgramName::Token2022 => "Token2022",
            ProgramName::AssociatedToken => "AssociatedToken",
            ProgramName::Memo => "Memo",
        }
    }
    /// The constant in `bunker_rt::ids`.
    pub fn rust_id(self) -> &'static str {
        match self {
            ProgramName::System => "SYSTEM",
            ProgramName::Token => "TOKEN",
            ProgramName::Token2022 => "TOKEN_2022",
            ProgramName::AssociatedToken => "ASSOCIATED_TOKEN",
            ProgramName::Memo => "MEMO",
        }
    }
    pub fn address(self) -> &'static str {
        match self {
            ProgramName::System => "11111111111111111111111111111111",
            ProgramName::Token => "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA",
            ProgramName::Token2022 => "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb",
            ProgramName::AssociatedToken => "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL",
            ProgramName::Memo => "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcctKind {
    PqSigner,
    FeePayer,
    Any,
    Program(ProgramName),
    /// Index into `Program::states`.
    State(usize),
}

#[derive(Clone, Debug)]
pub enum SeedPart {
    /// A string literal's bytes.
    Bytes(Vec<u8>),
    /// An account's address.
    Key(String),
    /// A typed value, as its little-endian bytes (an address as its 32 bytes).
    Value(Expr),
}

#[derive(Clone, Debug)]
pub struct Acct {
    pub name: String,
    pub docs: Vec<String>,
    pub kind: AcctKind,
    pub writable: bool,
    pub init: bool,
    pub seeds: Option<Vec<SeedPart>>,
    /// `has_one(field)`: the state's `field` must be this instruction's account of that name.
    pub has_one: Vec<String>,
    pub payer: Option<String>,
    pub address: Option<Expr>,
}

impl Acct {
    pub fn signs(&self) -> bool {
        matches!(self.kind, AcctKind::PqSigner | AcctKind::FeePayer)
    }
}

#[derive(Clone, Debug)]
pub struct Instr {
    pub name: String,
    pub docs: Vec<String>,
    pub tag: u8,
    pub params: Vec<(String, Ty)>,
    pub accounts: Vec<Acct>,
    pub body: Vec<Stmt>,
    pub uses_clock: bool,
    pub uses_return: bool,
}

impl Instr {
    pub fn pq_signers(&self) -> impl Iterator<Item = &Acct> {
        self.accounts.iter().filter(|a| a.kind == AcctKind::PqSigner)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockField {
    Slot,
    Epoch,
    UnixTimestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Min,
    Max,
    MulDiv,
    MulDivUp,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub ty: Ty,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(u128),
    Bool(bool),
    Local(String),
    Const(String),
    /// A field of a state account: `vault.total`.
    Field { acct: String, field: String },
    /// An account's address: `owner.key`.
    Key(String),
    /// An account's lamports: `vault.lamports`.
    Lamports(String),
    Clock(ClockField),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Cast(Box<Expr>),
    Builtin(Builtin, Vec<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Let { name: String, ty: Ty, value: Expr },
    SetLocal { name: String, op: AssignOp, value: Expr },
    SetField { acct: String, field: String, op: AssignOp, value: Expr },
    Require { cond: Expr, error: String },
    Fail { error: String },
    If { cond: Expr, then: Vec<Stmt>, els: Option<Vec<Stmt>> },
    Emit { event: usize, values: Vec<Expr> },
    Return(Option<Expr>),
    /// System Program transfer. `signed_by_seeds`: `from` is a PDA this program signs for.
    SolTransfer { from: String, to: String, amount: Expr, signed_by_seeds: bool },
    /// Lamports out of a program-owned account.
    Pay { from: String, to: String, amount: Expr },
    Log(String),
}
