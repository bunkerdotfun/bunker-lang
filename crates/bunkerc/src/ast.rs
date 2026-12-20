//! The syntax tree, as written. `check` turns it into the typed IR in `ir`.

use crate::diag::Span;

#[derive(Clone, Debug)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub docs: Vec<String>,
    pub name: Ident,
    pub id: Option<(String, Span)>,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Const(ConstDef),
    State(StructDef),
    Event(StructDef),
    Error(ErrorDef),
    Instruction(InstrDef),
    Fn(FnDef),
}

#[derive(Clone, Debug)]
pub struct TypeRef {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct ConstDef {
    pub docs: Vec<String>,
    pub name: Ident,
    pub ty: TypeRef,
    pub value: Expr,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub docs: Vec<String>,
    pub name: Ident,
    pub ty: TypeRef,
}

/// A `state` (program-owned account type) or an `event`.
#[derive(Clone, Debug)]
pub struct StructDef {
    pub docs: Vec<String>,
    pub name: Ident,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug)]
pub struct ErrorDef {
    pub docs: Vec<String>,
    pub name: Ident,
    pub message: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: Ident,
    pub ty: TypeRef,
}

#[derive(Clone, Debug)]
pub struct FnDef {
    pub docs: Vec<String>,
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: TypeRef,
    pub body: Block,
}

#[derive(Clone, Debug)]
pub struct InstrDef {
    pub docs: Vec<String>,
    pub name: Ident,
    pub tag: Option<(u128, Span)>,
    pub params: Vec<Param>,
    pub accounts: Vec<AccountDecl>,
    pub body: Block,
}

#[derive(Clone, Debug)]
pub struct AccountDecl {
    pub docs: Vec<String>,
    pub name: Ident,
    pub kind: AccountKind,
    pub kind_span: Span,
    pub mods: Vec<Modifier>,
}

#[derive(Clone, Debug)]
pub enum AccountKind {
    /// `pq signer`: authorizes; must be post-quantum.
    PqSigner,
    /// `fee_payer`: signs only to pay fees and rent; its address can't be read.
    FeePayer,
    /// `signer`: refused by the checker, with a hint.
    PlainSigner,
    /// `account`: any account, unchecked unless modifiers say otherwise.
    Any,
    /// `program System`.
    Program(Ident),
    /// A `state` type of this program.
    State(Ident),
}

#[derive(Clone, Debug)]
pub enum Modifier {
    Mut(Span),
    Init(Span),
    Seeds(Vec<Expr>, Span),
    HasOne(Ident, Span),
    Payer(Ident, Span),
    Address(Expr, Span),
}

impl Modifier {
    pub fn span(&self) -> Span {
        match self {
            Modifier::Mut(s) | Modifier::Init(s) | Modifier::Seeds(_, s) => *s,
            Modifier::HasOne(_, s) | Modifier::Payer(_, s) | Modifier::Address(_, s) => *s,
        }
    }
    pub fn word(&self) -> &'static str {
        match self {
            Modifier::Mut(_) => "mut",
            Modifier::Init(_) => "init",
            Modifier::Seeds(..) => "seeds",
            Modifier::HasOne(..) => "has_one",
            Modifier::Payer(..) => "payer",
            Modifier::Address(..) => "address",
        }
    }
}

pub type Block = Vec<Stmt>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Set,
    Add,
    Sub,
    Mul,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Let { name: Ident, ty: Option<TypeRef>, value: Expr },
    Assign { target: Expr, op: AssignOp, value: Expr, span: Span },
    Require { cond: Expr, error: Ident },
    Fail { error: Ident },
    If { cond: Expr, then: Block, els: Option<Block> },
    Emit { event: Ident, fields: Vec<(Ident, Expr)> },
    Return { value: Option<Expr>, span: Span },
    Expr(Expr),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Not,
    Neg,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(u128),
    Bool(bool),
    Str(String),
    Name(String),
    Field(Box<Expr>, Ident),
    Call(Vec<Ident>, Vec<Expr>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Cast(Box<Expr>, TypeRef),
}
