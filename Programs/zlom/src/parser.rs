//! Parser ZLOM-a: tokeny -> drzewo komend.
//!
//! Gramatyka (uproszczona, jak sh):
//!   lista    := and_or ((';' | '&') and_or)*
//!   and_or   := potok (('&&' | '||') potok)*
//!   potok    := komenda ('|' komenda)*
//!   komenda  := (przypisanie | słowo | przekierowanie)*

use crate::lexer::{is_valid_name, Part, Token, Word};

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub fd: u8, // 0 = stdin, 1 = stdout, 2 = stderr
    pub append: bool,
    pub target: Word,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SimpleCommand {
    pub assignments: Vec<(String, Word)>,
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub commands: Vec<SimpleCommand>,
    pub background: bool,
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

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

pub fn parse(tokens: Vec<Token>) -> Result<CommandList, String> {
    let mut parser = Parser { tokens, pos: 0 };
    parser.parse_list()
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn parse_list(&mut self) -> Result<CommandList, String> {
        let mut items = Vec::new();
        loop {
            // Puste separatory na początku i między komendami pomijamy.
            while matches!(self.peek(), Some(Token::Semi)) {
                self.next();
            }
            if self.peek().is_none() {
                break;
            }
            let item = self.parse_and_or()?;
            items.push(item);
            match self.peek() {
                None => break,
                Some(Token::Semi) => {
                    self.next();
                }
                Some(Token::Amp) => {
                    self.next();
                }
                Some(Token::Word(_)) => {
                    // Poprzedni and_or skończył się na & (tło), więc
                    // następna komenda może stać bez separatora: `a & b`.
                }
                Some(other) => {
                    return Err(format!("nieoczekiwany token: {}", describe(other)));
                }
            }
        }
        Ok(CommandList { items })
    }

    fn parse_and_or(&mut self) -> Result<AndOr, String> {
        let first = self.parse_pipeline()?;
        let mut rest = Vec::new();
        loop {
            match self.peek() {
                Some(Token::And) => {
                    self.next();
                    rest.push((true, self.parse_pipeline()?));
                }
                Some(Token::Or) => {
                    self.next();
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

    fn parse_pipeline(&mut self) -> Result<Pipeline, String> {
        let mut commands = vec![self.parse_simple()?];
        while matches!(self.peek(), Some(Token::Pipe)) {
            self.next();
            commands.push(self.parse_simple()?);
        }
        Ok(Pipeline {
            commands,
            background: false,
        })
    }

    fn parse_simple(&mut self) -> Result<SimpleCommand, String> {
        let mut cmd = SimpleCommand::default();
        let mut seen_word = false;
        loop {
            match self.peek().cloned() {
                Some(Token::Word(word)) => {
                    self.next();
                    if !seen_word {
                        if let Some((name, value)) = split_assignment(&word) {
                            cmd.assignments.push((name, value));
                            continue;
                        }
                    }
                    seen_word = true;
                    cmd.words.push(word);
                }
                Some(Token::Gt) | Some(Token::GtGt) | Some(Token::Lt)
                | Some(Token::ErrGt) | Some(Token::ErrGtGt) => {
                    let op = self.next().unwrap();
                    let (fd, append) = match op {
                        Token::Gt => (1, false),
                        Token::GtGt => (1, true),
                        Token::Lt => (0, false),
                        Token::ErrGt => (2, false),
                        _ => (2, true),
                    };
                    match self.next() {
                        Some(Token::Word(target)) => {
                            cmd.redirects.push(Redirect { fd, append, target });
                        }
                        _ => return Err("brak pliku po przekierowaniu".to_string()),
                    }
                }
                _ => break,
            }
        }
        if cmd.words.is_empty() && cmd.assignments.is_empty() && cmd.redirects.is_empty() {
            return Err("pusta komenda".to_string());
        }
        Ok(cmd)
    }
}

fn describe(token: &Token) -> &'static str {
    match token {
        Token::Word(_) => "słowo",
        Token::Pipe => "|",
        Token::Or => "||",
        Token::And => "&&",
        Token::Semi => ";",
        Token::Amp => "&",
        Token::Gt => ">",
        Token::GtGt => ">>",
        Token::Lt => "<",
        Token::ErrGt => "2>",
        Token::ErrGtGt => "2>>",
    }
}

/// Rozpoznaje `NAZWA=wartość` na początku komendy.
/// Nazwa i `=` muszą być literalne i niecytowane, jak w sh.
fn split_assignment(word: &Word) -> Option<(String, Word)> {
    let first = word.parts.first()?;
    let text = match first {
        Part::Lit { text, quoted: false } => text,
        _ => return None,
    };
    let eq = text.find('=')?;
    let name = &text[..eq];
    if !is_valid_name(name) {
        return None;
    }
    let mut value_parts = Vec::new();
    let rest = &text[eq + 1..];
    if !rest.is_empty() {
        value_parts.push(Part::Lit {
            text: rest.to_string(),
            quoted: false,
        });
    }
    value_parts.extend(word.parts[1..].iter().cloned());
    Some((name.to_string(), Word { parts: value_parts }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    fn parse_line(line: &str) -> CommandList {
        parse(tokenize(line).unwrap()).unwrap()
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
        let cmd = &list.items[0].first.commands[0];
        assert_eq!(cmd.assignments.len(), 2);
        assert_eq!(cmd.assignments[0].0, "FOO");
        assert_eq!(cmd.words.len(), 2);
        assert_eq!(cmd.redirects.len(), 3);
        assert_eq!(cmd.redirects[1].fd, 2);
        assert!(cmd.redirects[1].append);
    }

    #[test]
    fn assignment_only_and_semicolons() {
        let list = parse_line("X=1; echo $X;");
        assert_eq!(list.items.len(), 2);
        assert!(list.items[0].first.commands[0].words.is_empty());
    }

    #[test]
    fn errors() {
        assert!(parse(tokenize("| echo").unwrap()).is_err());
        assert!(parse(tokenize("echo |").unwrap()).is_err());
        assert!(parse(tokenize("echo >").unwrap()).is_err());
        assert!(parse(tokenize("echo &&").unwrap()).is_err());
    }
}
