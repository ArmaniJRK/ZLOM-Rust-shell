//! Wspólna reprezentacja pośrednia (IR) obsługiwanego podzbioru języków.
//! Każdy język ma frontend (źródło -> IR) i backend (IR -> źródło),
//! więc N języków wymaga 2N konwerterów, a nie N².

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Int,
    Float,
    Str,
    Bool,
    Void,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Expr(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Int(String),
    Float(String),
    Str(String),
    Bool(bool),
    Var(String),
    /// String z interpolacją: f"...{x}...", `...${x}`, "...#{x}", format!(...)
    Interp(Vec<Part>),
    Bin(Box<Expr>, String, Box<Expr>),
    Unary(String, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Let {
        name: String,
        ty: Option<Type>,
        value: Expr,
    },
    Assign {
        name: String,
        /// None dla "=", Some("+") dla "+=" itd.
        op: Option<String>,
        value: Expr,
    },
    Print {
        args: Vec<Expr>,
        newline: bool,
    },
    If {
        cond: Expr,
        then: Vec<Stmt>,
        els: Vec<Stmt>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    /// for var in start..end (end wyłączny), krok step (domyślnie 1)
    ForRange {
        var: String,
        start: Expr,
        end: Expr,
        step: Option<Expr>,
        body: Vec<Stmt>,
    },
    Return(Option<Expr>),
    ExprStmt(Expr),
    Break,
    Continue,
    Comment(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: String,
    pub params: Vec<(String, Option<Type>)>,
    pub ret: Option<Type>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Function(Function),
    Stmt(Stmt),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub items: Vec<Item>,
}

impl Program {
    /// Czy program ma instrukcje najwyższego poziomu (poza funkcjami)?
    pub fn has_top_level(&self) -> bool {
        self.items.iter().any(|i| matches!(i, Item::Stmt(_)))
    }
}
