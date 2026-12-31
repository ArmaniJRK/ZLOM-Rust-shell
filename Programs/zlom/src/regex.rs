//! Mały silnik wyrażeń regularnych dla `[[ tekst =~ regex ]]`
//! z grupami przechwytującymi (BASH_REMATCH[0] = całe dopasowanie,
//! BASH_REMATCH[1..] = grupy).
//!
//! Obsługiwany podzbiór ERE (jak bash): literały, `.`, `* + ? {n,m}`
//! (też leniwe `*?` itd. — parsowane, kolejność prób odwrotna),
//! klasy `[...]` z zakresami, negacją `[^...]` i klasami POSIX
//! `[:alpha:]` itd., kotwice `^ $`, grupy `(...)` i `(?:...)`,
//! alternatywy `|`, ucieczki `\d \D \w \W \s \S \b \B \n \t \r`
//! oraz `\` przed znakiem specjalnym = literał.
//!
//! Semantyka dopasowania: najwcześniejszy start, z niego najdłuższe
//! dopasowanie (POSIX ERE jak w bashu, nie Perl). Implementacja to
//! backtracking wyliczający stany (pozycja + przechwycenia) z limitem
//! kroków — patologiczne wzorce typu `(a+)+$` na długim tekście mogą
//! wyczerpać limit i wtedy dopasowanie może się nie znaleźć.
//! Brak: backreferencji `\1`, lookaheadów, flag inline `(?i)`.

#[derive(Clone, Debug)]
enum ClassItem {
    Range(char, char),
    Posix(String, bool), // (nazwa, zanegowana)
}

#[derive(Clone, Debug)]
enum Pred {
    Exact(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
}

impl Pred {
    fn matches(&self, c: char) -> bool {
        match self {
            Pred::Exact(expected) => c == *expected,
            Pred::Any => true,
            Pred::Class { negated, items } => {
                let inside = items.iter().any(|item| match item {
                    ClassItem::Range(lo, hi) => *lo <= c && c <= *hi,
                    ClassItem::Posix(name, item_negated) => posix_match(name, c) != *item_negated,
                });
                inside != *negated
            }
        }
    }
}

fn posix_match(name: &str, c: char) -> bool {
    match name {
        "alpha" => c.is_ascii_alphabetic(),
        "digit" => c.is_ascii_digit(),
        "alnum" => c.is_ascii_alphanumeric(),
        "upper" => c.is_ascii_uppercase(),
        "lower" => c.is_ascii_lowercase(),
        "space" => c.is_whitespace(),
        "blank" => c == ' ' || c == '\t',
        "punct" => c.is_ascii_punctuation(),
        "xdigit" => c.is_ascii_hexdigit(),
        "cntrl" => c.is_control(),
        "print" => !c.is_control(),
        "graph" => !c.is_control() && c != ' ',
        "word" => c.is_ascii_alphanumeric() || c == '_',
        _ => false,
    }
}

#[derive(Clone, Debug)]
enum Node {
    Pred(Pred),
    AssertStart,
    AssertEnd,
    WordBoundary(bool), // true = \b, false = \B
    Group(Option<usize>, Box<Node>),
    Alt(Vec<Vec<Node>>),
    Repeat {
        inner: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
}

type Caps = Vec<Option<(usize, usize)>>;

#[derive(Clone)]
struct State {
    pos: usize,
    caps: Caps,
}

struct Matcher<'a> {
    text: &'a [char],
    budget: usize,
}

const MAX_STATES: usize = 20000;

impl<'a> Matcher<'a> {
    fn match_seq(&mut self, nodes: &[Node], states: Vec<State>) -> Vec<State> {
        let mut current = states;
        for node in nodes {
            let mut next: Vec<State> = Vec::new();
            for state in current {
                if self.budget == 0 {
                    break;
                }
                self.budget -= 1;
                next.extend(self.match_node(node, state));
                if next.len() > MAX_STATES {
                    next.truncate(MAX_STATES);
                    break;
                }
            }
            // Deduplikacja identycznych stanów ogranicza eksplozję
            // przy zagnieżdżonych kwantyfikatorach.
            let mut deduped: Vec<State> = Vec::new();
            for state in next {
                if !deduped
                    .iter()
                    .any(|s: &State| s.pos == state.pos && s.caps == state.caps)
                {
                    deduped.push(state);
                }
            }
            current = deduped;
            if current.is_empty() {
                break;
            }
        }
        current
    }

    fn match_node(&mut self, node: &Node, state: State) -> Vec<State> {
        if self.budget == 0 {
            return Vec::new();
        }
        self.budget -= 1;
        match node {
            Node::Pred(pred) => {
                if state.pos < self.text.len() && pred.matches(self.text[state.pos]) {
                    vec![State {
                        pos: state.pos + 1,
                        caps: state.caps,
                    }]
                } else {
                    Vec::new()
                }
            }
            Node::AssertStart => {
                if state.pos == 0 {
                    vec![state]
                } else {
                    Vec::new()
                }
            }
            Node::AssertEnd => {
                if state.pos == self.text.len() {
                    vec![state]
                } else {
                    Vec::new()
                }
            }
            Node::WordBoundary(want) => {
                let before = state.pos > 0 && is_word_char(self.text[state.pos - 1]);
                let after = state.pos < self.text.len() && is_word_char(self.text[state.pos]);
                if (before != after) == *want {
                    vec![state]
                } else {
                    Vec::new()
                }
            }
            Node::Group(index, inner) => {
                let start = state.pos;
                let mut results = self.match_node(inner, state);
                if let Some(index) = index {
                    for result in &mut results {
                        if *index < result.caps.len() {
                            result.caps[*index] = Some((start, result.pos));
                        }
                    }
                }
                results
            }
            Node::Alt(alternatives) => {
                let mut results = Vec::new();
                for alternative in alternatives {
                    results.extend(self.match_seq(alternative, vec![state.clone()]));
                    if results.len() > MAX_STATES {
                        results.truncate(MAX_STATES);
                        break;
                    }
                }
                results
            }
            Node::Repeat {
                inner,
                min,
                max,
                greedy,
            } => self.match_repeat(inner, *min, *max, *greedy, state, 0),
        }
    }

    fn match_repeat(
        &mut self,
        inner: &Node,
        min: usize,
        max: Option<usize>,
        greedy: bool,
        state: State,
        _count: usize,
    ) -> Vec<State> {
        // Iteracyjnie warstwami: rekurencja raz na powtórzenie
        // przepełniała stos dla `a*` na długim tekście, zanim budżet
        // kroków zdążył zadziałać.
        let mut layers: Vec<Vec<State>> = vec![vec![state]];
        let mut empty_results: Vec<(usize, State)> = Vec::new();
        let mut count = 0usize;
        loop {
            if max.is_some_and(|m| count >= m) || self.budget == 0 {
                break;
            }
            let current = layers.last().cloned().unwrap_or_default();
            let mut next: Vec<State> = Vec::new();
            for state in current {
                if self.budget == 0 {
                    break;
                }
                for candidate in self.match_node(inner, state.clone()) {
                    if candidate.pos == state.pos {
                        if count + 1 >= min {
                            empty_results.push((count + 1, candidate));
                        }
                    } else if !next
                        .iter()
                        .any(|s: &State| s.pos == candidate.pos && s.caps == candidate.caps)
                    {
                        next.push(candidate);
                        if next.len() >= MAX_STATES {
                            break;
                        }
                    }
                }
                if next.len() >= MAX_STATES {
                    break;
                }
            }
            if next.is_empty() {
                break;
            }
            count += 1;
            layers.push(next);
            if count > self.text.len() + 1 {
                break;
            }
        }
        let mut results = Vec::new();
        let push_layer = |results: &mut Vec<State>, layer_count: usize, layer: &[State]| {
            if layer_count >= min {
                results.extend(layer.iter().cloned());
            }
            for (empty_count, state) in &empty_results {
                if *empty_count == layer_count {
                    results.push(state.clone());
                }
            }
        };
        if greedy {
            for layer_count in (0..layers.len()).rev() {
                push_layer(&mut results, layer_count, &layers[layer_count]);
                if results.len() >= MAX_STATES {
                    results.truncate(MAX_STATES);
                    break;
                }
            }
        } else {
            for (layer_count, layer) in layers.iter().enumerate() {
                push_layer(&mut results, layer_count, layer);
                if results.len() >= MAX_STATES {
                    results.truncate(MAX_STATES);
                    break;
                }
            }
        }
        results
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Szuka dopasowania w tekście. Zwraca wektor BASH_REMATCH:
/// [całe dopasowanie, grupa1, grupa2, ...] (grupa bez dopasowania
/// = pusty string), albo None, gdy brak dopasowania.
pub fn regex_search(pattern: &str, text: &str) -> Result<Option<Vec<String>>, String> {
    let mut parser = Parser {
        chars: pattern.chars().collect(),
        pos: 0,
        groups: 0,
        depth: 0,
    };
    let alternatives = parser.parse_alt()?;
    if parser.pos != parser.chars.len() {
        return Err(format!("złe wyrażenie regularne: {pattern}"));
    }
    let text_chars: Vec<char> = text.chars().collect();
    let mut matcher = Matcher {
        text: &text_chars,
        budget: 400_000,
    };
    for start in 0..=text_chars.len() {
        let initial = State {
            pos: start,
            caps: vec![None; parser.groups + 1],
        };
        let mut results = Vec::new();
        for alternative in &alternatives {
            results.extend(matcher.match_seq(alternative, vec![initial.clone()]));
        }
        if results.is_empty() {
            continue;
        }
        // Najdłuższe dopasowanie z tego startu (POSIX); remis wygrywa
        // pierwszy znaleziony w kolejności prób (zachłannej).
        let mut best = results[0].clone();
        for state in results.into_iter().skip(1) {
            if state.pos > best.pos {
                best = state;
            }
        }
        let mut groups = Vec::with_capacity(parser.groups + 1);
        groups.push(text_chars[start..best.pos].iter().collect::<String>());
        for index in 1..=parser.groups {
            match best.caps.get(index).copied().flatten() {
                Some((from, to)) => groups.push(text_chars[from..to].iter().collect()),
                None => groups.push(String::new()),
            }
        }
        return Ok(Some(groups));
    }
    Ok(None)
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    groups: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn parse_alt(&mut self) -> Result<Vec<Vec<Node>>, String> {
        let mut alternatives = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            alternatives.push(self.parse_concat()?);
        }
        Ok(alternatives)
    }

    fn parse_concat(&mut self) -> Result<Vec<Node>, String> {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            nodes.push(self.parse_repeat()?);
        }
        Ok(nodes)
    }

    fn parse_repeat(&mut self) -> Result<Node, String> {
        let mut atom = self.parse_atom()?;
        loop {
            let (min, max) = match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    (0, None)
                }
                Some('+') => {
                    self.pos += 1;
                    (1, None)
                }
                Some('?') => {
                    self.pos += 1;
                    (0, Some(1))
                }
                Some('{') => {
                    let save = self.pos;
                    match self.parse_brace_repeat() {
                        Some(bounds) => bounds,
                        None => {
                            self.pos = save;
                            break;
                        }
                    }
                }
                _ => break,
            };
            let greedy = if self.peek() == Some('?') {
                self.pos += 1;
                false
            } else {
                true
            };
            atom = Node::Repeat {
                inner: Box::new(atom),
                min,
                max,
                greedy,
            };
        }
        Ok(atom)
    }

    fn parse_brace_repeat(&mut self) -> Option<(usize, Option<usize>)> {
        // self.chars[self.pos] == '{'
        let mut j = self.pos + 1;
        let mut min_text = String::new();
        while j < self.chars.len() && self.chars[j].is_ascii_digit() {
            min_text.push(self.chars[j]);
            j += 1;
        }
        if min_text.is_empty() {
            return None;
        }
        let min: usize = min_text.parse().ok()?;
        if j < self.chars.len() && self.chars[j] == '}' {
            self.pos = j + 1;
            return Some((min, Some(min)));
        }
        if j < self.chars.len() && self.chars[j] == ',' {
            j += 1;
            let mut max_text = String::new();
            while j < self.chars.len() && self.chars[j].is_ascii_digit() {
                max_text.push(self.chars[j]);
                j += 1;
            }
            if j < self.chars.len() && self.chars[j] == '}' {
                self.pos = j + 1;
                if max_text.is_empty() {
                    return Some((min, None));
                }
                let max: usize = max_text.parse().ok()?;
                if max < min {
                    return None;
                }
                return Some((min, Some(max.min(min + 1000))));
            }
        }
        None
    }

    fn parse_atom(&mut self) -> Result<Node, String> {
        let c = self.peek().ok_or("koniec wyrażenia regularnego")?;
        self.pos += 1;
        Ok(match c {
            '.' => Node::Pred(Pred::Any),
            '^' => Node::AssertStart,
            '$' => Node::AssertEnd,
            '(' => {
                if self.depth >= 64 {
                    return Err("za głębokie zagnieżdżenie grup regex (limit 64)".to_string());
                }
                if self.groups >= 100 {
                    return Err("za dużo grup przechwytujących regex (limit 100)".to_string());
                }
                // (?:...) — grupa bez przechwytywania.
                let capturing =
                    if self.peek() == Some('?') && self.chars.get(self.pos + 1) == Some(&':') {
                        self.pos += 2;
                        false
                    } else {
                        true
                    };
                let index = if capturing {
                    self.groups += 1;
                    Some(self.groups)
                } else {
                    None
                };
                self.depth += 1;
                let alternatives = self.parse_alt();
                self.depth -= 1;
                let alternatives = alternatives?;
                if self.peek() == Some(')') {
                    self.pos += 1;
                    Node::Group(index, Box::new(Node::Alt(alternatives)))
                } else {
                    return Err("brak ) w wyrażeniu regularnym".to_string());
                }
            }
            '[' => Node::Pred(self.parse_class()?),
            '\\' => {
                let escaped = self.peek().ok_or("ukośnik na końcu regexa")?;
                self.pos += 1;
                match escaped {
                    'd' | 'D' | 'w' | 'W' | 's' | 'S' => Node::Pred(escape_class(escaped)),
                    'b' => Node::WordBoundary(true),
                    'B' => Node::WordBoundary(false),
                    'n' => Node::Pred(Pred::Exact('\n')),
                    't' => Node::Pred(Pred::Exact('\t')),
                    'r' => Node::Pred(Pred::Exact('\r')),
                    'A' => Node::AssertStart,
                    'z' => Node::AssertEnd,
                    '1'..='9' => {
                        return Err("backreferencje \\1 w regexie nie są obsługiwane".to_string())
                    }
                    other => Node::Pred(Pred::Exact(other)),
                }
            }
            other => Node::Pred(Pred::Exact(other)),
        })
    }

    fn parse_class(&mut self) -> Result<Pred, String> {
        // Po '['.
        let mut negated = false;
        if self.peek() == Some('^') {
            negated = true;
            self.pos += 1;
        }
        let mut items: Vec<ClassItem> = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek().ok_or("brak ] w klasie regexa")?;
            if c == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            // Klasa POSIX [:alpha:]
            if c == '[' && self.chars.get(self.pos + 1) == Some(&':') {
                let mut j = self.pos + 2;
                let mut name = String::new();
                while j + 1 < self.chars.len()
                    && !(self.chars[j] == ':' && self.chars[j + 1] == ']')
                {
                    name.push(self.chars[j]);
                    j += 1;
                }
                if j + 1 < self.chars.len() {
                    items.push(ClassItem::Posix(name, false));
                    self.pos = j + 2;
                    continue;
                }
            }
            self.pos += 1;
            // Ucieczki klasowe w środku: [\d], [\w-], [\s] itd.
            if c == '\\' {
                let escaped = self.peek().ok_or("ukośnik w klasie regexa")?;
                self.pos += 1;
                match escaped {
                    'd' => items.push(ClassItem::Posix("digit".into(), false)),
                    'D' => items.push(ClassItem::Posix("digit".into(), true)),
                    'w' => items.push(ClassItem::Posix("word".into(), false)),
                    'W' => items.push(ClassItem::Posix("word".into(), true)),
                    's' => items.push(ClassItem::Posix("space".into(), false)),
                    'S' => items.push(ClassItem::Posix("space".into(), true)),
                    'n' => items.push(ClassItem::Range('\n', '\n')),
                    't' => items.push(ClassItem::Range('\t', '\t')),
                    'r' => items.push(ClassItem::Range('\r', '\r')),
                    other => items.push(ClassItem::Range(other, other)),
                }
                continue;
            }
            let lo = c;
            if self.peek() == Some('-')
                && self
                    .chars
                    .get(self.pos + 1)
                    .map(|c| *c != ']')
                    .unwrap_or(false)
            {
                self.pos += 1;
                let mut hi = self.chars[self.pos];
                self.pos += 1;
                if hi == '\\' {
                    hi = self.peek().ok_or("ukośnik w klasie regexa")?;
                    self.pos += 1;
                }
                items.push(ClassItem::Range(lo, hi));
            } else {
                items.push(ClassItem::Range(lo, lo));
            }
        }
        Ok(Pred::Class { negated, items })
    }
}

fn escape_class(escaped: char) -> Pred {
    let (name, negated) = match escaped {
        'd' => ("digit", false),
        'D' => ("digit", true),
        'w' => ("word", false),
        'W' => ("word", true),
        's' => ("space", false),
        'S' => ("space", true),
        _ => unreachable!(),
    };
    Pred::Class {
        negated: false,
        items: vec![ClassItem::Posix(name.to_string(), negated)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(pattern: &str, text: &str) -> Option<Vec<String>> {
        regex_search(pattern, text).unwrap()
    }

    #[test]
    fn capture_groups() {
        assert_eq!(
            search(r"^([0-9]+)-([0-9]+)$", "123-45"),
            Some(vec!["123-45".into(), "123".into(), "45".into()])
        );
        assert_eq!(
            search(r"([a-z]+)@([a-z]+)\.([a-z]+)", "poczta: jan@firma.pl!"),
            Some(vec![
                "jan@firma.pl".into(),
                "jan".into(),
                "firma".into(),
                "pl".into()
            ])
        );
        // Grupa, która nie wzięła udziału, jest pusta.
        assert_eq!(
            search(r"^(a)|(b)$", "b"),
            Some(vec!["b".into(), "".into(), "b".into()])
        );
        // Zagnieżdżenie i powtórzenie grupy (ostatnia iteracja).
        assert_eq!(
            search(r"^((ab)+)$", "ababab"),
            Some(vec!["ababab".into(), "ababab".into(), "ab".into()])
        );
        assert_eq!(search(r"^a+$", "aaa"), Some(vec!["aaa".into()]));
        assert_eq!(search(r"^a+$", "aab"), None);
    }

    #[test]
    fn classes_escapes_bounds() {
        assert_eq!(search(r"\d{2,4}", "x12345y"), Some(vec!["1234".into()]));
        assert_eq!(search(r"[^0-9]+", "123abc456"), Some(vec!["abc".into()]));
        assert_eq!(
            search(r"[[:alpha:]]+", "  abc123"),
            Some(vec!["abc".into()])
        );
        assert_eq!(search(r"\w+", "  a_b-1"), Some(vec!["a_b".into()]));
        assert_eq!(search(r"a.c", "axc"), Some(vec!["axc".into()]));
        assert_eq!(search(r"a\.c", "axc"), None);
        assert_eq!(search(r"colou?r", "color"), Some(vec!["color".into()]));
        assert_eq!(search(r"^(?:ab)+$", "abab"), Some(vec!["abab".into()]));
        assert_eq!(search(r"\bfoo\b", "a foo bar"), Some(vec!["foo".into()]));
        assert!(regex_search(r"(a", "a").is_err());
        assert!(regex_search(r"[a", "a").is_err());
    }
    #[test]
    fn long_repeat_does_not_recurse() {
        let text = "a".repeat(100_000);
        let found = regex_search("^a*$", &text).unwrap().unwrap();
        assert_eq!(found[0].len(), 100_000);
    }
}
