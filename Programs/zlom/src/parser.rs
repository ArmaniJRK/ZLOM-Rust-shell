//! Parser ZLOM-a: tokeny -> drzewo komend.
//!
//! Gramatyka (jak bash/sh):
//!   lista    := and_or ((';' | '&' | '\n') and_or)*
//!   and_or   := potok (('&&' | '||') potok)*
//!   potok    := ['!'] komenda (('|' | '|&') komenda)*
//!   komenda  := prosta | if | for | while | until | case | funkcja
//!             | '{' lista '}' | '(' lista ')' | '((...))' | '[[...]]'
//!
//! Błąd `Incomplete` znaczy, że wejście urwało się w środku konstrukcji
//! (brak `fi`, `done`, `}`...) — REPL dokłada wtedy kolejną linię (PS2),
//! a [`is_complete`] jest do tego helperem.

use crate::lexer::{
    is_valid_function_name, is_valid_name, tokenize, Part, Pos, RedirKind, Token, Word,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub fd: i32, // 0 = stdin, 1 = stdout, 2 = stderr; -1 przy {nazwa}>...
    /// `{nazwa}>plik`: wykonawca przydziela wolny fd i zapisuje go
    /// do zmiennej `nazwa`.
    pub fd_var: Option<String>,
    pub kind: RedirKind,
    pub target: Option<Word>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AssignValue {
    Scalar(Word),
    Array(Vec<Word>),
}

/// Przypisanie `NAZWA=wartość`, `NAZWA+=wartość`, `arr[i]=wartość`,
/// `arr=(a b c)`, `arr+=(d)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    pub name: String,
    pub index: Option<String>,
    pub append: bool,
    pub value: AssignValue,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SimpleCommand {
    pub assignments: Vec<Assignment>,
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CaseTerm {
    Break,       // ;;
    FallThrough, // ;&  — wykonaj ciało następnej gałęzi bez sprawdzania
    Resume,      // ;;& — sprawdź następne wzorce
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaseArm {
    pub patterns: Vec<Word>,
    pub body: CommandList,
    pub term: CaseTerm,
}

/// Element `[[ ... ]]`.
#[derive(Debug, Clone, PartialEq)]
pub enum CondPart {
    Word(Word),
    And,
    Or,
    LParen,
    RParen,
    Lt,
    Gt,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CommandKind {
    Simple(SimpleCommand),
    If {
        cond: CommandList,
        then: CommandList,
        elifs: Vec<(CommandList, CommandList)>,
        else_: Option<CommandList>,
    },
    /// `words: None` = `for x; do` (iteruj po "$@").
    For {
        name: String,
        words: Option<Vec<Word>>,
        body: CommandList,
    },
    Select {
        name: String,
        words: Option<Vec<Word>>,
        body: CommandList,
    },
    ArithFor {
        init: String,
        cond: String,
        step: String,
        body: CommandList,
    },
    While {
        cond: CommandList,
        body: CommandList,
        until: bool,
    },
    Case {
        word: Word,
        arms: Vec<CaseArm>,
    },
    FunctionDef {
        name: String,
        body: Box<CommandNode>,
    },
    Group {
        list: CommandList,
        subshell: bool,
    },
    ArithCmd {
        expr: String,
    },
    Cond {
        parts: Vec<CondPart>,
    },
    /// `coproc [NAZWA] komenda` / `coproc [NAZWA] { ...; }`.
    Coproc {
        name: String,
        body: Box<CommandNode>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandNode {
    pub kind: CommandKind,
    pub redirects: Vec<Redirect>,
}

impl CommandNode {
    fn new(kind: CommandKind) -> Self {
        CommandNode {
            kind,
            redirects: Vec::new(),
        }
    }

    /// Przybliżony opis do `jobs`/xtrace.
    pub fn describe(&self) -> String {
        match &self.kind {
            CommandKind::Simple(cmd) => cmd
                .words
                .iter()
                .map(|w| w.raw_text())
                .collect::<Vec<_>>()
                .join(" "),
            CommandKind::If { .. } => "if ...; fi".to_string(),
            CommandKind::For { name, .. } => format!("for {name} ...; done"),
            CommandKind::Select { name, .. } => format!("select {name} ...; done"),
            CommandKind::ArithFor {
                init, cond, step, ..
            } => {
                format!("for (({init}; {cond}; {step})); do ...; done")
            }
            CommandKind::While { until, .. } => {
                format!("{} ...; done", if *until { "until" } else { "while" })
            }
            CommandKind::Case { .. } => "case ...; esac".to_string(),
            CommandKind::FunctionDef { name, .. } => format!("{name}() {{ ...; }}"),
            CommandKind::Group { subshell, .. } => {
                if *subshell {
                    "(...)".to_string()
                } else {
                    "{ ...; }".to_string()
                }
            }
            CommandKind::ArithCmd { expr } => format!("(({expr}))"),
            CommandKind::Cond { .. } => "[[ ... ]]".to_string(),
            CommandKind::Coproc { name, body } => {
                format!("coproc {name} {}", body.describe())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub commands: Vec<CommandNode>,
    /// `pipe_both[i]` = potok między komendą i i i+1 to `|&` (też stderr).
    pub pipe_both: Vec<bool>,
    pub background: bool,
    pub negate: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AndOr {
    pub first: Pipeline,
    /// (czy &&, potok) — false oznacza ||.
    pub rest: Vec<(bool, Pipeline)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommandList {
    pub items: Vec<AndOr>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    Incomplete(String, Option<Pos>),
    Syntax(String, Option<Pos>),
}

impl ParseError {
    pub fn message(&self) -> &str {
        match self {
            ParseError::Incomplete(m, _) | ParseError::Syntax(m, _) => m,
        }
    }
    pub fn is_incomplete(&self) -> bool {
        matches!(self, ParseError::Incomplete(_, _))
    }
    pub fn pos(&self) -> Option<Pos> {
        match self {
            ParseError::Incomplete(_, pos) | ParseError::Syntax(_, pos) => *pos,
        }
    }
    pub fn with_pos(mut self, pos: Pos) -> ParseError {
        match &mut self {
            ParseError::Incomplete(_, slot) | ParseError::Syntax(_, slot) => {
                if slot.is_none() {
                    *slot = Some(pos);
                }
            }
        }
        self
    }
    /// Ten sam błąd z pozycją przesuniętą o początek segmentu źródła.
    pub fn shifted(mut self, base_line: usize, base_col: usize) -> ParseError {
        match &mut self {
            ParseError::Incomplete(_, slot) | ParseError::Syntax(_, slot) => {
                if let Some(pos) = slot {
                    *pos = pos.shifted(base_line, base_col);
                }
            }
        }
        self
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.pos() {
            Some(pos) => write!(f, "{pos}: {}", self.message()),
            None => write!(f, "{}", self.message()),
        }
    }
}

fn syntax(msg: impl Into<String>) -> ParseError {
    ParseError::Syntax(msg.into(), None)
}

fn incomplete(msg: impl Into<String>) -> ParseError {
    ParseError::Incomplete(msg.into(), None)
}

/// Czy wejście jest kompletną konstrukcją, czy REPL ma dokleić kolejną
/// linię z promptem PS2 (`> `). Niedomknięte cudzysłowy, `$(`, `if` bez
/// `fi`, `for`/`while` bez `done`, `case` bez `esac`, funkcja bez `}`,
/// końcowe `&&`/`|`/`\` itd. dają `false`. Błąd składni (nie urwanie)
/// daje `true` — linia idzie do wykonania i pokazuje błąd.
pub fn is_complete(input: &str) -> bool {
    let tokens = match tokenize(input) {
        Ok(tokens) => tokens,
        Err(e) => return !e.is_incomplete(),
    };
    match parse(tokens) {
        Ok(_) => true,
        Err(e) => !e.is_incomplete(),
    }
}

pub fn parse(tokens: Vec<Token>) -> Result<CommandList, ParseError> {
    let positions = vec![Pos { line: 1, col: 1 }; tokens.len()];
    parse_pos(tokens.into_iter().zip(positions).collect())
}

/// Jak [`parse`], ale tokeny niosą pozycje ze źródła — błędy składni
/// wskazują linię i kolumnę tokenu, przy którym parser stanął
/// (przy urwanej konstrukcji: ostatniego tokenu).
pub fn parse_pos(tokens: Vec<(Token, Pos)>) -> Result<CommandList, ParseError> {
    let (tokens, positions): (Vec<Token>, Vec<Pos>) = tokens.into_iter().unzip();
    let mut parser = Parser {
        tokens,
        positions,
        pos: 0,
        depth: 0,
    };
    let list = parser.parse_list(&[])?;
    parser.skip_separators();
    if let Some(token) = parser.peek() {
        return Err(parser.err_syntax(format!("nieoczekiwany token: {}", describe(token))));
    }
    Ok(list)
}

struct Parser {
    tokens: Vec<Token>,
    positions: Vec<Pos>,
    pos: usize,
    /// Zagnieżdżenie konstrukcji — limit chroni stos przed
    /// złośliwym `((((...` (panic/DoS zamiast błędu składni).
    depth: usize,
}

impl Parser {
    /// Pozycja bieżącego tokenu; na końcu wejścia ostatniego tokenu.
    fn current_pos(&self) -> Pos {
        self.positions
            .get(self.pos)
            .or_else(|| self.positions.last())
            .copied()
            .unwrap_or(Pos { line: 1, col: 1 })
    }

    fn err_syntax(&self, msg: impl Into<String>) -> ParseError {
        syntax(msg).with_pos(self.current_pos())
    }

    fn err_incomplete(&self, msg: impl Into<String>) -> ParseError {
        incomplete(msg).with_pos(self.current_pos())
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.tokens.get(self.pos + offset)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    /// Słowo kluczowe w bieżącej pozycji (literał bez cytowania).
    fn peek_keyword(&self) -> Option<String> {
        match self.peek() {
            Some(Token::Word(word)) => word.as_unquoted_literal(),
            _ => None,
        }
    }

    fn skip_separators(&mut self) {
        while matches!(self.peek(), Some(Token::Semi) | Some(Token::Newline)) {
            self.next();
        }
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek(), Some(Token::Newline)) {
            self.next();
        }
    }

    /// Jeden separator (`;` albo nowa linia) + dalsze nowe linie:
    /// nagłówek `for x; do`. Drugi `;` zostaje i zgłasza błąd dalej.
    fn skip_one_separator(&mut self) {
        if matches!(self.peek(), Some(Token::Semi) | Some(Token::Newline)) {
            self.next();
        }
        self.skip_newlines();
    }

    fn expect_keyword(&mut self, keyword: &str) -> Result<(), ParseError> {
        self.skip_newlines();
        match self.peek_keyword() {
            Some(word) if word == keyword => {
                self.next();
                Ok(())
            }
            _ if self.peek().is_none() => Err(self.err_incomplete(format!("brak `{keyword}`"))),
            _ => Err(self.err_syntax(format!(
                "oczekiwano `{keyword}`, jest: {}",
                self.peek().map(describe).unwrap_or("koniec")
            ))),
        }
    }

    /// Puste ciało konstrukcji: na końcu wejścia to urwanie (PS2),
    /// w środku błąd składni.
    fn require_nonempty(&self, list: &CommandList, msg: &str) -> Result<(), ParseError> {
        if list.items.is_empty() {
            if self.peek().is_none() {
                Err(self.err_incomplete(msg.to_string()))
            } else {
                Err(self.err_syntax(msg.to_string()))
            }
        } else {
            Ok(())
        }
    }

    fn parse_list(&mut self, stop: &[&str]) -> Result<CommandList, ParseError> {
        let mut items = Vec::new();
        loop {
            // Tylko nowe linie mogą stać przed komendą: samotny `;`
            // (na początku, po `;`, po `then`/`do`) to błąd składni
            // jak w bashu, nie pusty separator.
            self.skip_newlines();
            if matches!(self.peek(), Some(Token::Semi)) {
                return Err(self.err_syntax("nieoczekiwany token: ;"));
            }
            match self.peek() {
                None => break,
                Some(
                    Token::RParen
                    | Token::RBrace
                    | Token::DSemi
                    | Token::SemiAmp
                    | Token::DSemiAmp
                    | Token::CondEnd,
                ) => break,
                Some(Token::Word(_)) => {
                    if let Some(word) = self.peek_keyword() {
                        if stop.contains(&word.as_str()) {
                            break;
                        }
                    }
                }
                Some(_) => {}
            }
            let item = self.parse_and_or()?;
            let background = item
                .rest
                .last()
                .map(|(_, pipeline)| pipeline.background)
                .unwrap_or(item.first.background);
            items.push(item);
            match self.peek() {
                None => break,
                Some(Token::Semi) | Some(Token::Newline) => {
                    self.next();
                }
                Some(Token::Word(_)) => {
                    // Bez separatora może stać tylko słowo stop albo
                    // komenda po `&` (tło); `if true then ...` i
                    // `{ echo; } echo` to błędy jak w bashu.
                    if let Some(word) = self.peek_keyword() {
                        if stop.contains(&word.as_str()) {
                            break;
                        }
                    }
                    if !background {
                        return Err(self.err_syntax(format!(
                            "nieoczekiwany token: {} (brak separatora ; albo nowej linii)",
                            describe(self.peek().unwrap())
                        )));
                    }
                }
                Some(
                    Token::RParen
                    | Token::RBrace
                    | Token::DSemi
                    | Token::SemiAmp
                    | Token::DSemiAmp
                    | Token::CondEnd,
                ) => break,
                Some(other) => {
                    return Err(
                        self.err_syntax(format!("nieoczekiwany token: {}", describe(other)))
                    );
                }
            }
        }
        Ok(CommandList { items })
    }

    fn parse_and_or(&mut self) -> Result<AndOr, ParseError> {
        let first = self.parse_pipeline()?;
        let mut rest = Vec::new();
        loop {
            match self.peek() {
                Some(Token::And) => {
                    self.next();
                    self.skip_newlines();
                    rest.push((true, self.parse_pipeline()?));
                }
                Some(Token::Or) => {
                    self.next();
                    self.skip_newlines();
                    rest.push((false, self.parse_pipeline()?));
                }
                _ => break,
            }
        }
        let mut and_or = AndOr { first, rest };
        // Końcowe & = tło dla ostatniego potoku w łańcuchu.
        if matches!(self.peek(), Some(Token::Amp)) {
            self.next();
            if let Some((_, last)) = and_or.rest.last_mut() {
                last.background = true;
            } else {
                and_or.first.background = true;
            }
        }
        Ok(and_or)
    }

    fn parse_pipeline(&mut self) -> Result<Pipeline, ParseError> {
        let mut negate = false;
        // `! ! cmd` neguje dwukrotnie (jak w bashu).
        while self.peek_keyword().as_deref() == Some("!") {
            negate = !negate;
            self.next();
            self.skip_newlines();
        }
        let mut commands = vec![self.parse_command()?];
        let mut pipe_both = Vec::new();
        loop {
            match self.peek() {
                Some(Token::Pipe) => {
                    self.next();
                    self.skip_newlines();
                    pipe_both.push(false);
                    commands.push(self.parse_command()?);
                }
                Some(Token::PipeBoth) => {
                    self.next();
                    self.skip_newlines();
                    pipe_both.push(true);
                    commands.push(self.parse_command()?);
                }
                _ => break,
            }
        }
        Ok(Pipeline {
            commands,
            pipe_both,
            background: false,
            negate,
        })
    }

    fn parse_command(&mut self) -> Result<CommandNode, ParseError> {
        if self.depth >= 128 {
            return Err(
                self.err_syntax("za głębokie zagnieżdżenie konstrukcji (limit 128)".to_string())
            );
        }
        self.depth += 1;
        let result = self.parse_command_inner();
        self.depth -= 1;
        result
    }

    fn parse_command_inner(&mut self) -> Result<CommandNode, ParseError> {
        match self.peek().cloned() {
            None => Err(self.err_incomplete("brak komendy")),
            Some(Token::ArithCmd(expr)) => {
                self.next();
                let mut node = CommandNode::new(CommandKind::ArithCmd { expr });
                node.redirects = self.parse_redirects()?;
                Ok(node)
            }
            Some(Token::CondStart) => self.parse_cond(),
            Some(Token::LBrace) => {
                self.next();
                let list = self.parse_list(&[])?;
                self.require_nonempty(&list, "pusta grupa { }")?;
                match self.next() {
                    Some(Token::RBrace) => {}
                    None => return Err(self.err_incomplete("brak `}`")),
                    Some(other) => {
                        return Err(
                            self.err_syntax(format!("oczekiwano `}}`, jest: {}", describe(&other)))
                        )
                    }
                }
                let mut node = CommandNode::new(CommandKind::Group {
                    list,
                    subshell: false,
                });
                node.redirects = self.parse_redirects()?;
                Ok(node)
            }
            Some(Token::LParen) => {
                self.next();
                let list = self.parse_list(&[])?;
                self.require_nonempty(&list, "pusta podpowłoka ( ) (użyj `:`)")?;
                match self.next() {
                    Some(Token::RParen) => {}
                    None => return Err(self.err_incomplete("brak `)`")),
                    Some(other) => {
                        return Err(
                            self.err_syntax(format!("oczekiwano `)`, jest: {}", describe(&other)))
                        )
                    }
                }
                let mut node = CommandNode::new(CommandKind::Group {
                    list,
                    subshell: true,
                });
                node.redirects = self.parse_redirects()?;
                Ok(node)
            }
            Some(Token::Word(word)) => {
                if let Some(keyword) = word.as_unquoted_literal() {
                    match keyword.as_str() {
                        "if" => return self.parse_if(),
                        "for" => return self.parse_for(false),
                        "select" => return self.parse_for(true),
                        "while" => return self.parse_while(false),
                        "until" => return self.parse_while(true),
                        "case" => return self.parse_case(),
                        "coproc" => return self.parse_coproc(),
                        "function" => return self.parse_function_keyword(),
                        "then" | "elif" | "else" | "fi" | "do" | "done" | "esac" | "in" => {
                            return Err(self.err_syntax(format!("nieoczekiwane `{keyword}`")));
                        }
                        _ => {}
                    }
                    // Definicja funkcji: nazwa ( ) ciało
                    if is_valid_function_name(&keyword)
                        && matches!(self.peek_at(1), Some(Token::LParen))
                        && matches!(self.peek_at(2), Some(Token::RParen))
                    {
                        self.next(); // nazwa
                        self.next(); // (
                        self.next(); // )
                        self.skip_newlines();
                        let body = self.parse_command()?;
                        return Ok(CommandNode::new(CommandKind::FunctionDef {
                            name: keyword,
                            body: Box::new(body),
                        }));
                    }
                }
                self.parse_simple()
            }
            Some(Token::Redirect(_)) => self.parse_simple(),
            Some(other) => {
                Err(self.err_syntax(format!("nieoczekiwany token: {}", describe(&other))))
            }
        }
    }

    fn parse_if(&mut self) -> Result<CommandNode, ParseError> {
        self.next(); // if
        let cond = self.parse_list(&["then"])?;
        self.require_nonempty(&cond, "pusty warunek if")?;
        self.expect_keyword("then")?;
        let then = self.parse_list(&["elif", "else", "fi"])?;
        self.require_nonempty(&then, "puste ciało then (użyj `:`)")?;
        let mut elifs = Vec::new();
        while self.peek_keyword().as_deref() == Some("elif") {
            self.next();
            let elif_cond = self.parse_list(&["then"])?;
            self.require_nonempty(&elif_cond, "pusty warunek elif")?;
            self.expect_keyword("then")?;
            let elif_body = self.parse_list(&["elif", "else", "fi"])?;
            self.require_nonempty(&elif_body, "puste ciało elif (użyj `:`)")?;
            elifs.push((elif_cond, elif_body));
        }
        let else_ = if self.peek_keyword().as_deref() == Some("else") {
            self.next();
            let body = self.parse_list(&["fi"])?;
            self.require_nonempty(&body, "puste ciało else (użyj `:`)")?;
            Some(body)
        } else {
            None
        };
        self.expect_keyword("fi")?;
        let mut node = CommandNode::new(CommandKind::If {
            cond,
            then,
            elifs,
            else_,
        });
        node.redirects = self.parse_redirects()?;
        Ok(node)
    }

    fn parse_for(&mut self, select: bool) -> Result<CommandNode, ParseError> {
        self.next(); // for / select
        self.skip_newlines();
        // for ((init; cond; step))
        if !select {
            if let Some(Token::ArithCmd(expr)) = self.peek().cloned() {
                self.next();
                let parts = split_arith_for(&expr);
                let (init, cond, step) = match parts.as_slice() {
                    [a, b, c] => (a.clone(), b.clone(), c.clone()),
                    _ => return Err(self.err_syntax("for ((...)) wymaga init; warunek; krok")),
                };
                self.skip_one_separator();
                self.expect_keyword("do")?;
                let body = self.parse_list(&["done"])?;
                self.require_nonempty(&body, "puste ciało pętli (użyj `:`)")?;
                self.expect_keyword("done")?;
                let mut node = CommandNode::new(CommandKind::ArithFor {
                    init,
                    cond,
                    step,
                    body,
                });
                node.redirects = self.parse_redirects()?;
                return Ok(node);
            }
        }
        let name = match self.next() {
            Some(Token::Word(word)) => match word.as_unquoted_literal() {
                Some(name) if is_valid_name(&name) => name,
                _ => return Err(self.err_syntax("zła nazwa zmiennej w for")),
            },
            None => return Err(self.err_incomplete("brak zmiennej w for")),
            Some(other) => {
                return Err(self.err_syntax(format!(
                    "oczekiwano zmiennej w for, jest: {}",
                    describe(&other)
                )))
            }
        };
        // Opcjonalne `in słowa...` do ; albo nowej linii.
        let mut words: Option<Vec<Word>> = None;
        // `for x in a b; do` i `for x; do` i `for x\n do`.
        let save = self.pos;
        self.skip_newlines();
        if self.peek_keyword().as_deref() == Some("in") {
            self.next();
            let mut list = Vec::new();
            loop {
                match self.peek().cloned() {
                    Some(Token::Word(word)) => {
                        self.next();
                        list.push(word);
                    }
                    Some(Token::LBrace) => {
                        self.next();
                        list.push(literal_word("{"));
                    }
                    Some(Token::RBrace) => {
                        self.next();
                        list.push(literal_word("}"));
                    }
                    _ => break,
                }
            }
            words = Some(list);
        } else {
            self.pos = save;
        }
        self.skip_one_separator();
        self.expect_keyword("do")?;
        let body = self.parse_list(&["done"])?;
        self.require_nonempty(&body, "puste ciało pętli (użyj `:`)")?;
        self.expect_keyword("done")?;
        let mut node = CommandNode::new(if select {
            CommandKind::Select { name, words, body }
        } else {
            CommandKind::For { name, words, body }
        });
        node.redirects = self.parse_redirects()?;
        Ok(node)
    }

    fn parse_while(&mut self, until: bool) -> Result<CommandNode, ParseError> {
        self.next(); // while / until
        let cond = self.parse_list(&["do"])?;
        self.require_nonempty(&cond, "pusty warunek pętli")?;
        self.expect_keyword("do")?;
        let body = self.parse_list(&["done"])?;
        self.require_nonempty(&body, "puste ciało pętli (użyj `:`)")?;
        self.expect_keyword("done")?;
        let mut node = CommandNode::new(CommandKind::While { cond, body, until });
        node.redirects = self.parse_redirects()?;
        Ok(node)
    }

    fn parse_case(&mut self) -> Result<CommandNode, ParseError> {
        self.next(); // case
        self.skip_newlines();
        let word = match self.next() {
            Some(Token::Word(word)) => word,
            None => return Err(self.err_incomplete("brak słowa w case")),
            Some(other) => {
                return Err(self.err_syntax(format!(
                    "oczekiwano słowa w case, jest: {}",
                    describe(&other)
                )))
            }
        };
        self.skip_newlines();
        if self.peek_keyword().as_deref() == Some("in") {
            self.next();
        } else if self.peek().is_none() {
            return Err(self.err_incomplete("brak `in` w case"));
        } else {
            return Err(self.err_syntax(format!(
                "oczekiwano `in` w case, jest: {}",
                describe(self.peek().unwrap())
            )));
        }
        let mut arms = Vec::new();
        loop {
            self.skip_separators();
            match self.peek() {
                None => return Err(self.err_incomplete("brak `esac`")),
                _ if self.peek_keyword().as_deref() == Some("esac") => {
                    self.next();
                    break;
                }
                _ => {}
            }
            if matches!(self.peek(), Some(Token::LParen)) {
                self.next();
            }
            // Wzorce rozdzielone |, zakończone ).
            let mut patterns = Vec::new();
            loop {
                match self.next() {
                    Some(Token::Word(pattern)) => patterns.push(pattern),
                    Some(Token::LBrace) => patterns.push(literal_word("{")),
                    Some(Token::RBrace) => patterns.push(literal_word("}")),
                    None => return Err(self.err_incomplete("brak wzorca w case")),
                    Some(other) => {
                        return Err(self.err_syntax(format!(
                            "oczekiwano wzorca w case, jest: {}",
                            describe(&other)
                        )))
                    }
                }
                match self.peek() {
                    Some(Token::Pipe) => {
                        self.next();
                        self.skip_newlines();
                    }
                    Some(Token::RParen) => {
                        self.next();
                        break;
                    }
                    None => return Err(self.err_incomplete("brak `)` po wzorcu case")),
                    Some(other) => {
                        return Err(self.err_syntax(format!(
                            "oczekiwano `)` w case, jest: {}",
                            describe(other)
                        )))
                    }
                }
            }
            let body = self.parse_list(&["esac"])?;
            let term = match self.peek() {
                Some(Token::DSemi) => {
                    self.next();
                    CaseTerm::Break
                }
                Some(Token::SemiAmp) => {
                    self.next();
                    CaseTerm::FallThrough
                }
                Some(Token::DSemiAmp) => {
                    self.next();
                    CaseTerm::Resume
                }
                _ if self.peek_keyword().as_deref() == Some("esac") => CaseTerm::Break,
                None => return Err(self.err_incomplete("brak `esac`")),
                Some(other) => {
                    return Err(
                        self.err_syntax(format!("nieoczekiwany token w case: {}", describe(other)))
                    )
                }
            };
            arms.push(CaseArm {
                patterns,
                body,
                term,
            });
        }
        let mut node = CommandNode::new(CommandKind::Case { word, arms });
        node.redirects = self.parse_redirects()?;
        Ok(node)
    }

    fn parse_function_keyword(&mut self) -> Result<CommandNode, ParseError> {
        self.next(); // function
        self.skip_newlines();
        let name = match self.next() {
            Some(Token::Word(word)) => match word.as_unquoted_literal() {
                Some(name) if is_valid_function_name(&name) => name,
                _ => return Err(self.err_syntax("zła nazwa funkcji")),
            },
            None => return Err(self.err_incomplete("brak nazwy funkcji")),
            Some(other) => {
                return Err(self.err_syntax(format!(
                    "oczekiwano nazwy funkcji, jest: {}",
                    describe(&other)
                )))
            }
        };
        if matches!(self.peek(), Some(Token::LParen))
            && matches!(self.peek_at(1), Some(Token::RParen))
        {
            self.next();
            self.next();
        }
        self.skip_newlines();
        let body = self.parse_command()?;
        Ok(CommandNode::new(CommandKind::FunctionDef {
            name,
            body: Box::new(body),
        }))
    }

    /// `coproc CMD args`, `coproc { cmds; }`, `coproc NAZWA { cmds; }`,
    /// `coproc NAZWA ( cmds )`. Nazwa jest rozpoznawana tylko przed
    /// konstrukcją złożoną (jak w bashu); inaczej pierwsze słowo to
    /// komenda. Domyślna nazwa: COPROC.
    fn parse_coproc(&mut self) -> Result<CommandNode, ParseError> {
        self.next(); // coproc
        self.skip_newlines();
        let mut name = "COPROC".to_string();
        if let Some(Token::Word(word)) = self.peek().cloned() {
            if let Some(candidate) = word.as_unquoted_literal() {
                if is_valid_name(&candidate)
                    && matches!(self.peek_at(1), Some(Token::LBrace) | Some(Token::LParen))
                {
                    name = candidate;
                    self.next();
                    self.skip_newlines();
                }
            }
        }
        match self.peek() {
            None => Err(self.err_incomplete("brak komendy po coproc")),
            Some(Token::Semi) | Some(Token::Newline) | Some(Token::And) | Some(Token::Or)
            | Some(Token::Pipe) | Some(Token::Amp) => {
                Err(self.err_syntax("brak komendy po coproc"))
            }
            _ => {
                let body = self.parse_command()?;
                Ok(CommandNode::new(CommandKind::Coproc {
                    name,
                    body: Box::new(body),
                }))
            }
        }
    }

    fn parse_cond(&mut self) -> Result<CommandNode, ParseError> {
        self.next(); // [[
        let mut parts = Vec::new();
        loop {
            match self.next() {
                Some(Token::CondEnd) => break,
                Some(Token::Word(word)) => parts.push(CondPart::Word(word)),
                Some(Token::And) => parts.push(CondPart::And),
                Some(Token::Or) => parts.push(CondPart::Or),
                Some(Token::LParen) => parts.push(CondPart::LParen),
                Some(Token::RParen) => parts.push(CondPart::RParen),
                Some(Token::Redirect(op)) if op.kind == RedirKind::Read => parts.push(CondPart::Lt),
                Some(Token::Redirect(op)) if op.kind == RedirKind::Write => {
                    parts.push(CondPart::Gt)
                }
                None => return Err(self.err_incomplete("brak `]]`")),
                Some(other) => {
                    return Err(self
                        .err_syntax(format!("nieoczekiwany token w [[ ]]: {}", describe(&other))))
                }
            }
        }
        if parts.is_empty() {
            return Err(self.err_syntax("puste [[ ]]"));
        }
        let mut node = CommandNode::new(CommandKind::Cond { parts });
        node.redirects = self.parse_redirects()?;
        Ok(node)
    }

    fn parse_redirects(&mut self) -> Result<Vec<Redirect>, ParseError> {
        let mut redirects = Vec::new();
        while let Some(Token::Redirect(op)) = self.peek().cloned() {
            self.next();
            redirects.push(self.finish_redirect(op)?);
        }
        Ok(redirects)
    }

    fn finish_redirect(&mut self, op: crate::lexer::RedirOp) -> Result<Redirect, ParseError> {
        let needs_target = matches!(
            op.kind,
            RedirKind::DupWord
                | RedirKind::Read
                | RedirKind::Write
                | RedirKind::Append
                | RedirKind::ReadWrite
                | RedirKind::Herestring
                | RedirKind::WriteBoth
                | RedirKind::AppendBoth
        );
        let target = if needs_target {
            match self.next() {
                Some(Token::Word(word)) => Some(word),
                None => return Err(self.err_incomplete("brak pliku po przekierowaniu")),
                Some(other) => {
                    return Err(self.err_syntax(format!(
                        "brak pliku po przekierowaniu, jest: {}",
                        describe(&other)
                    )))
                }
            }
        } else {
            None
        };
        let fd = op.fd.unwrap_or(if op.fd_var.is_some() {
            -1 // przydzieli wykonawca ({nazwa}>...)
        } else {
            match op.kind {
                RedirKind::Read | RedirKind::ReadWrite | RedirKind::Herestring => 0,
                RedirKind::Heredoc { .. } => 0,
                _ => 1,
            }
        });
        Ok(Redirect {
            fd,
            fd_var: op.fd_var,
            kind: op.kind,
            target,
        })
    }

    fn parse_simple(&mut self) -> Result<CommandNode, ParseError> {
        let mut cmd = SimpleCommand::default();
        let mut seen_word = false;
        loop {
            match self.peek().cloned() {
                Some(Token::Word(word)) => {
                    self.next();
                    if !seen_word {
                        if let Some(assignment) = split_assignment(&word) {
                            cmd.assignments.push(assignment);
                            continue;
                        }
                    }
                    seen_word = true;
                    cmd.words.push(word);
                }
                Some(Token::Redirect(op)) => {
                    self.next();
                    let redirect = self.finish_redirect(op)?;
                    cmd.redirects.push(redirect);
                }
                // { } [[ ]] jako argumenty są literalne, jak w bashu.
                Some(Token::LBrace) if seen_word => {
                    self.next();
                    cmd.words.push(literal_word("{"));
                }
                Some(Token::RBrace) if seen_word => {
                    self.next();
                    cmd.words.push(literal_word("}"));
                }
                Some(Token::CondStart) if seen_word => {
                    self.next();
                    cmd.words.push(literal_word("[["));
                }
                Some(Token::CondEnd) if seen_word => {
                    self.next();
                    cmd.words.push(literal_word("]]"));
                }
                _ => break,
            }
        }
        if cmd.words.is_empty() && cmd.assignments.is_empty() && cmd.redirects.is_empty() {
            return match self.peek() {
                None => Err(self.err_incomplete("brak komendy")),
                Some(other) => {
                    Err(self.err_syntax(format!("nieoczekiwany token: {}", describe(other))))
                }
            };
        }
        Ok(CommandNode::new(CommandKind::Simple(cmd)))
    }
}

fn literal_word(text: &str) -> Word {
    Word {
        parts: vec![Part::Lit {
            text: text.to_string(),
            quoted: false,
        }],
    }
}

/// Dzieli nagłówek `for ((init; cond; step))` na trzy części po `;`
/// na głębokości nawiasów 0.
fn split_arith_for(expr: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for c in expr.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    parts.push(current);
    parts
}

fn describe(token: &Token) -> &'static str {
    match token {
        Token::Word(_) => "słowo",
        Token::Pipe => "|",
        Token::PipeBoth => "|&",
        Token::Or => "||",
        Token::And => "&&",
        Token::Semi => ";",
        Token::DSemi => ";;",
        Token::SemiAmp => ";&",
        Token::DSemiAmp => ";;&",
        Token::Amp => "&",
        Token::Newline => "nowa linia",
        Token::LParen => "(",
        Token::RParen => ")",
        Token::LBrace => "{",
        Token::RBrace => "}",
        Token::CondStart => "[[",
        Token::CondEnd => "]]",
        Token::ArithCmd(_) => "((...))",
        Token::Redirect(_) => "przekierowanie",
    }
}

/// Rozpoznaje przypisanie na początku komendy (też po local/export/declare):
/// `NAZWA=wartość`, `NAZWA+=wartość`, `arr[indeks]=wartość`, `arr=(a b)`.
/// Nazwa i `=` muszą być literalne i niecytowane, jak w sh.
pub fn split_assignment(word: &Word) -> Option<Assignment> {
    let first = word.parts.first()?;
    let text = match first {
        Part::Lit {
            text,
            quoted: false,
        } => text,
        _ => return None,
    };
    // Indeks z częściami słowa: map[$k]=v, map["a b"]=v, arr[$i]=v —
    // pierwszy literał to tylko `nazwa[`, reszta stoi w kolejnych
    // częściach. Rekonstruujemy tekst indeksu do ekspansji.
    if !text.contains('=') {
        if let Some(open) = text.find('[') {
            let name = &text[..open];
            if is_valid_name(name) && open + 1 == text.len() {
                return split_assignment_subscript(word, name);
            }
        }
        return None;
    }
    let eq = text.find('=')?;
    let lhs = &text[..eq];
    let (name, index, append) = parse_assign_lhs(lhs)?;
    let rest = &text[eq + 1..];
    // arr=(a b c): po = stoi literał tablicy jako następna część słowa.
    if rest.is_empty() && index.is_none() {
        if let Some(Part::ArrayLit { elems }) = word.parts.get(1) {
            if word.parts.len() == 2 {
                return Some(Assignment {
                    name,
                    index,
                    append,
                    value: AssignValue::Array(elems.clone()),
                });
            }
            return None;
        }
    }
    let mut value_parts = Vec::new();
    if !rest.is_empty() {
        value_parts.push(Part::Lit {
            text: rest.to_string(),
            quoted: false,
        });
    }
    value_parts.extend(word.parts[1..].iter().cloned());
    Some(Assignment {
        name,
        index,
        append,
        value: AssignValue::Scalar(Word { parts: value_parts }),
    })
}

/// `nazwa[indeks]=wartość`, gdy indeks zawiera $zmienną albo
/// cytowanie (części słowa poza pierwszym literałem).
fn split_assignment_subscript(word: &Word, name: &str) -> Option<Assignment> {
    let mut index = String::new();
    for (idx, part) in word.parts.iter().enumerate().skip(1) {
        if let Part::Lit {
            text,
            quoted: false,
        } = part
        {
            if let Some(close) = text.find("]=") {
                index.push_str(&text[..close]);
                let mut value_parts = Vec::new();
                let rest = &text[close + 2..];
                if !rest.is_empty() {
                    value_parts.push(Part::Lit {
                        text: rest.to_string(),
                        quoted: false,
                    });
                }
                value_parts.extend(word.parts[idx + 1..].iter().cloned());
                return Some(Assignment {
                    name: name.to_string(),
                    index: Some(index),
                    append: false,
                    value: AssignValue::Scalar(Word { parts: value_parts }),
                });
            }
            if let Some(close) = text.find("]+=") {
                index.push_str(&text[..close]);
                let mut value_parts = Vec::new();
                let rest = &text[close + 3..];
                if !rest.is_empty() {
                    value_parts.push(Part::Lit {
                        text: rest.to_string(),
                        quoted: false,
                    });
                }
                value_parts.extend(word.parts[idx + 1..].iter().cloned());
                return Some(Assignment {
                    name: name.to_string(),
                    index: Some(index),
                    append: true,
                    value: AssignValue::Scalar(Word { parts: value_parts }),
                });
            }
            index.push_str(text);
        } else {
            index.push_str(&part_raw_text(part));
        }
    }
    None
}

/// Surowy tekst części słowa do rekonstrukcji indeksu przypisania.
fn part_raw_text(part: &Part) -> String {
    match part {
        Part::Lit { text, quoted: true } => format!("\"{text}\""),
        Part::Lit {
            text,
            quoted: false,
        } => text.clone(),
        Part::Var { name, .. } => format!("${name}"),
        Part::Param { raw, .. } => format!("${{{raw}}}"),
        Part::Special { kind, .. } => format!("${kind}"),
        _ => String::new(),
    }
}

fn parse_assign_lhs(lhs: &str) -> Option<(String, Option<String>, bool)> {
    if let Some(open) = lhs.find('[') {
        let name = &lhs[..open];
        if !is_valid_name(name) {
            return None;
        }
        let close = lhs.rfind(']')?;
        if close < open {
            return None;
        }
        let index = lhs[open + 1..close].to_string();
        let after = &lhs[close + 1..];
        let append = match after {
            "" => false,
            "+" => true,
            _ => return None,
        };
        Some((name.to_string(), Some(index), append))
    } else {
        let (name, append) = match lhs.strip_suffix('+') {
            Some(name) => (name, true),
            None => (lhs, false),
        };
        if !is_valid_name(name) {
            return None;
        }
        Some((name.to_string(), None, append))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_line(line: &str) -> CommandList {
        parse(tokenize(line).unwrap()).unwrap()
    }

    fn first_kind(line: &str) -> CommandKind {
        let list = parse_line(line);
        list.items[0].first.commands[0].kind.clone()
    }

    #[test]
    fn pipeline_and_or_background() {
        let list = parse_line("echo a | grep a && echo ok || echo blad &");
        assert_eq!(list.items.len(), 1);
        let item = &list.items[0];
        assert_eq!(item.first.commands.len(), 2);
        assert_eq!(item.rest.len(), 2);
        assert!(item.rest[0].0);
        assert!(!item.rest[1].0);
        assert!(item.rest[1].1.background);
    }

    #[test]
    fn assignments_and_redirects() {
        let list = parse_line("FOO=bar BAZ=$HOME cmd arg >out 2>>err <in");
        let cmd = match &list.items[0].first.commands[0].kind {
            CommandKind::Simple(cmd) => cmd,
            other => panic!("nie prosta komenda: {other:?}"),
        };
        assert_eq!(cmd.assignments.len(), 2);
        assert_eq!(cmd.assignments[0].name, "FOO");
        assert_eq!(cmd.words.len(), 2);
        assert_eq!(cmd.redirects.len(), 3);
        assert_eq!(cmd.redirects[1].fd, 2);
        assert_eq!(cmd.redirects[1].kind, RedirKind::Append);
    }

    #[test]
    fn assignment_only_and_semicolons() {
        let list = parse_line("X=1; echo $X;");
        assert_eq!(list.items.len(), 2);
        match &list.items[0].first.commands[0].kind {
            CommandKind::Simple(cmd) => assert!(cmd.words.is_empty()),
            other => panic!("nie prosta komenda: {other:?}"),
        }
    }

    #[test]
    fn array_assignments() {
        let list = parse_line("arr=(a b) arr[2]=c arr+=(d) x+=y");
        let cmd = match &list.items[0].first.commands[0].kind {
            CommandKind::Simple(cmd) => cmd,
            other => panic!("nie prosta komenda: {other:?}"),
        };
        assert_eq!(cmd.assignments.len(), 4);
        assert!(matches!(&cmd.assignments[0].value, AssignValue::Array(e) if e.len() == 2));
        assert_eq!(cmd.assignments[1].index.as_deref(), Some("2"));
        assert!(cmd.assignments[2].append);
        assert!(matches!(&cmd.assignments[2].value, AssignValue::Array(e) if e.len() == 1));
        assert!(cmd.assignments[3].append);
    }

    #[test]
    fn constructs() {
        assert!(matches!(
            first_kind("if true; then echo a; elif false; then echo b; else echo c; fi"),
            CommandKind::If { elifs, else_: Some(_), .. } if elifs.len() == 1
        ));
        assert!(matches!(
            first_kind("for x in a b; do echo $x; done"),
            CommandKind::For { words: Some(w), .. } if w.len() == 2
        ));
        assert!(matches!(
            first_kind("for x; do echo $x; done"),
            CommandKind::For { words: None, .. }
        ));
        assert!(matches!(
            first_kind("for ((i=0;i<3;i++)); do echo $i; done"),
            CommandKind::ArithFor { .. }
        ));
        assert!(matches!(
            first_kind("while read x; do echo $x; done < plik"),
            CommandKind::While { until: false, .. }
        ));
        assert!(matches!(
            first_kind("case $x in a|b) echo ab;; *) echo inne;; esac"),
            CommandKind::Case { arms, .. } if arms.len() == 2 && arms[0].patterns.len() == 2
        ));
        assert!(matches!(
            first_kind("f() { echo hi; }"),
            CommandKind::FunctionDef { name, .. } if name == "f"
        ));
        assert!(matches!(
            first_kind("function f { echo hi; }"),
            CommandKind::FunctionDef { name, .. } if name == "f"
        ));
        assert!(matches!(
            first_kind("{ echo a; echo b; } >out"),
            CommandKind::Group {
                subshell: false,
                ..
            }
        ));
        assert!(matches!(
            first_kind("(cd /; pwd)"),
            CommandKind::Group { subshell: true, .. }
        ));
        assert!(matches!(
            first_kind("((x = 1))"),
            CommandKind::ArithCmd { .. }
        ));
        assert!(matches!(
            first_kind("[[ $x == a* ]]"),
            CommandKind::Cond { .. }
        ));
    }

    #[test]
    fn multiline_constructs() {
        let list = parse_line("if true\nthen\necho a\nfi\nfor x in 1 2\ndo\necho $x\ndone");
        assert_eq!(list.items.len(), 2);
        let list = parse_line("f() {\n echo jeden\n echo dwa\n}\nf");
        assert_eq!(list.items.len(), 2);
    }

    #[test]
    fn keywords_as_arguments() {
        // Słowa kluczowe tylko na początku komendy.
        let list = parse_line("echo if then fi do done");
        match &list.items[0].first.commands[0].kind {
            CommandKind::Simple(cmd) => assert_eq!(cmd.words.len(), 6),
            other => panic!("nie prosta komenda: {other:?}"),
        }
    }

    #[test]
    fn coproc_forms() {
        assert!(matches!(
            first_kind("coproc cat"),
            CommandKind::Coproc { name, .. } if name == "COPROC"
        ));
        assert!(matches!(
            first_kind("coproc MOJ { cat; }"),
            CommandKind::Coproc { name, .. } if name == "MOJ"
        ));
        assert!(matches!(
            first_kind("coproc { while read l; do echo $l; done; }"),
            CommandKind::Coproc { name, .. } if name == "COPROC"
        ));
        assert!(parse(tokenize("coproc").unwrap()).is_err());
    }

    #[test]
    fn errors() {
        assert!(parse(tokenize("| echo").unwrap()).is_err());
        assert!(parse(tokenize("echo >").unwrap()).is_err());
        assert!(parse(tokenize("fi").unwrap()).is_err());
        assert!(parse(tokenize("if true; then fi").unwrap()).is_err());
        // Samotny/podwójny `;`, pusta podpowłoka, case bez `in`,
        // brak separatora przed komendą — błędy jak w bashu.
        for bad in [
            "; echo hi",
            "{ echo a; ; }",
            "()",
            "( ; )",
            "case x esac",
            "case in esac",
            "for x; ; do echo; done",
            "if true; then echo a; fi echo b",
        ] {
            assert!(
                parse(tokenize(bad).unwrap()).is_err(),
                "powinno być błędem: {bad}"
            );
        }
        // Poprawne odpowiedniki nadal działają.
        for good in [
            "echo a; echo b",
            "(echo a)",
            "case in in esac",
            "case x in esac",
            "echo a & echo b",
            "if true\nthen\necho a\nfi",
        ] {
            assert!(
                parse(tokenize(good).unwrap()).is_ok(),
                "powinno działać: {good}"
            );
        }
    }

    #[test]
    fn double_negation() {
        let list = parse_line("! ! true");
        assert!(!list.items[0].first.negate);
        let list = parse_line("! ! ! false");
        assert!(list.items[0].first.negate);
        let list = parse_line("! false | true");
        assert!(list.items[0].first.negate);
    }

    #[test]
    fn error_positions() {
        let err = parse_pos(crate::lexer::tokenize_pos("echo b | | echo c").unwrap()).unwrap_err();
        assert_eq!(
            err.pos(),
            Some(crate::lexer::Pos { line: 1, col: 10 }),
            "błąd: {err}"
        );
        // `for i in; do` to poprawna pusta lista słów (jak w bashu).
        assert!(parse(tokenize("for i in; do echo x; done").unwrap()).is_ok());
        assert!(parse(tokenize("for i in do echo x; done").unwrap()).is_err());
    }

    #[test]
    fn incomplete_detection() {
        // Kompletne:
        assert!(is_complete("echo hi"));
        assert!(is_complete("if true; then echo; fi"));
        assert!(is_complete(""));
        assert!(is_complete("fi")); // błąd składni, ale kompletny
                                    // Niedokończone (PS2):
        assert!(!is_complete("echo 'abc"));
        assert!(!is_complete("echo \"abc"));
        assert!(!is_complete("echo $(echo hi"));
        assert!(!is_complete("if true; then echo"));
        assert!(!is_complete("for x in a b; do echo $x"));
        assert!(!is_complete("while true; do echo"));
        assert!(!is_complete("case $x in a) echo;;"));
        assert!(!is_complete("f() { echo hi;"));
        assert!(!is_complete("echo hi &&"));
        assert!(!is_complete("echo hi |"));
        assert!(!is_complete("echo hi \\"));
        assert!(!is_complete("cat <<EOF\ntresc"));
        assert!(is_complete("cat <<EOF\ntresc\nEOF"));
    }
}
