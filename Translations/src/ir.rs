//! Wspólna reprezentacja pośrednia (IR) obsługiwanego podzbioru języków.
//! Każdy język ma frontend (źródło -> IR) i backend (IR -> źródło),
//! więc N języków wymaga 2N konwerterów, a nie N².

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Type {
    Int,
    Float,
    Str,
    Bool,
    Void,
    List(Box<Type>),
    Dict(Box<Type>, Box<Type>),
    /// Instancja klasy zdefiniowanej w programie (nazwa klasy).
    Named(String),
    /// Domknięcie/funkcja jako wartość: typy parametrów i zwracany.
    Func(Vec<Type>, Box<Type>),
    #[default]
    Unknown,
}

impl Type {
    pub fn list_of(elem: Type) -> Type {
        Type::List(Box::new(elem))
    }
    pub fn is_numeric(&self) -> bool {
        matches!(self, Type::Int | Type::Float)
    }
    /// Promocja numeryczna: int+float -> float, zgodne typy -> ten typ.
    pub fn promote(a: &Type, b: &Type) -> Type {
        match (a, b) {
            (Type::Float, Type::Int) | (Type::Int, Type::Float) | (Type::Float, Type::Float) => {
                Type::Float
            }
            _ if a == b => a.clone(),
            (Type::Unknown, t) | (t, Type::Unknown) => t.clone(),
            _ => Type::Unknown,
        }
    }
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
    List(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    Index(Box<Expr>, Box<Expr>),
    /// Metoda znana IR (stdlib): upper/lower/trim/split/join/replace/
    /// contains/starts_with/ends_with/append/pop/len/keys/values/sort/
    /// reverse/map/filter/sum/min/max/first/last/index_of/insert/
    /// remove_at/slice/capitalize/title/is_empty/get/has_key/repeat/
    /// any/all
    Method(Box<Expr>, String, Vec<Expr>),
    /// Dostęp do pola: obj.field (self.field / this.field / @field
    /// normalizowane do obj = Var("self")).
    Field(Box<Expr>, String),
    /// Wywołanie metody użytkownika: obj.method(args).
    MethodCall(Box<Expr>, String, Vec<Expr>),
    /// Konstrukcja instancji klasy: Counter(5) / new Counter(5) /
    /// Counter.new(5) / Counter::new(5).
    New(String, Vec<Expr>),
    /// Domknięcie. Ciało znormalizowane do instrukcji; wyrażenie
    /// jednowierszowe to [Return(expr)]. Przechwytywanie zmiennych
    /// z otoczenia jest przez referencję (poza celem C).
    Lambda {
        params: Vec<(String, Option<Type>)>,
        body: Vec<Stmt>,
    },
    /// Wywołanie dowolnego wyrażenia: (lambda)(args), f()(args).
    CallExpr(Box<Expr>, Vec<Expr>),
    /// Zakres jako wartość (lista intów): range(a, b, step) /
    /// a..b / a until b. Koniec wyłączny.
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        step: Option<Box<Expr>>,
    },
    /// Wyrażenie warunkowe: a if cond else b / cond ? a : b.
    IfExpr {
        cond: Box<Expr>,
        then: Box<Expr>,
        els: Box<Expr>,
    },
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
    ForEach {
        var: String,
        iter: Expr,
        body: Vec<Stmt>,
    },
    Try {
        body: Vec<Stmt>,
        err_var: Option<String>,
        handler: Vec<Stmt>,
        finally: Vec<Stmt>,
    },
    Throw(Expr),
    SetIndex {
        target: Expr,
        index: Expr,
        op: Option<String>,
        value: Expr,
    },
    /// Przypisanie do pola: obj.field (=|+=|...) value.
    SetField {
        target: Expr,
        field: String,
        op: Option<String>,
        value: Expr,
    },
    Comment(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: String,
    pub params: Vec<(String, Option<Type>)>,
    pub ret: Option<Type>,
    pub body: Vec<Stmt>,
    /// Metoda statyczna klasy (bez self); dla funkcji wolnych false.
    pub is_static: bool,
}

impl Function {
    pub fn new(
        name: String,
        params: Vec<(String, Option<Type>)>,
        ret: Option<Type>,
        body: Vec<Stmt>,
    ) -> Self {
        Function {
            name,
            params,
            ret,
            body,
            is_static: false,
        }
    }
}

/// Pole klasy podstawowej. `default` to wartość początkowa
/// (inicjalizator pola / atrybut klasy), stosowana przed ciałem
/// konstruktora tam, gdzie język docelowy na to pozwala.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub ty: Option<Type>,
    pub default: Option<Expr>,
}

/// Klasa podstawowa: pola, opcjonalny konstruktor i metody.
/// Bez dziedziczenia, interfejsów i widoczności (private/public
/// nie są zachowywane). Konstruktor to Function o nazwie klasy,
/// parametrach bez self i ciele przypisującym pola przez
/// SetField na Var("self").
#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub name: String,
    pub fields: Vec<Field>,
    pub ctor: Option<Function>,
    pub methods: Vec<Function>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Function(Function),
    Class(Class),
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
