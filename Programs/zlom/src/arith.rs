//! Arytmetyka powłoki: `$((...))`, `((...))`, `let`, `for ((...))`,
//! indeksy tablic. Liczby całkowite i64 (jak bash na 64 bitach).
//!
//! Operatory (od najsłabszego wiązania): przypisanie `= += -= *= /= %=
//! <<= >>= &= |= ^=` (prawostronne), `?:`, `||`, `&&`, `|`, `^`, `&`,
//! `== !=`, `< <= > >=`, `<< >>`, `+ -`, `* / %`, `**` (prawostronne),
//! jednoargumentowe `- + ! ~ ++ --`, przyrostkowe `++ --`.
//! Zmienne gołe albo z `$`; wartość zmiennej jest sama wyrażeniem
//! (`x="1+2"; echo $((x))` daje 3), niezdefiniowana = 0.

use crate::shell::Shell;

pub fn eval(shell: &mut Shell, expr: &str) -> Result<i64, String> {
    let mut parser = ArithParser {
        shell,
        chars: expr.chars().collect(),
        pos: 0,
        depth: 0,
        recursion: 0,
    };
    parser.skip_ws();
    if parser.at_end() {
        return Ok(0);
    }
    let mut value = parser.parse_assign()?;
    while parser.eat(",") {
        value = parser.parse_assign()?;
    }
    parser.skip_ws();
    if !parser.at_end() {
        return Err(format!(
            "błąd składni w wyrażeniu: {}",
            parser.chars[parser.pos..].iter().collect::<String>()
        ));
    }
    Ok(value)
}

/// Ocena z limitem rekurencji wartości zmiennych (`x=y; y=x`).
fn eval_nested(shell: &mut Shell, expr: &str, depth: usize) -> Result<i64, String> {
    if depth > 32 {
        return Err("za głęboka rekurencja w arytmetyce".to_string());
    }
    let mut parser = ArithParser {
        shell,
        chars: expr.chars().collect(),
        pos: 0,
        depth,
        recursion: 0,
    };
    parser.skip_ws();
    if parser.at_end() {
        return Ok(0);
    }
    let value = parser.parse_assign()?;
    parser.skip_ws();
    if !parser.at_end() {
        return Err(format!("błąd składni w wyrażeniu: {expr}"));
    }
    Ok(value)
}

struct ArithParser<'a> {
    shell: &'a mut Shell,
    chars: Vec<char>,
    pos: usize,
    depth: usize,
    recursion: usize,
}

impl<'a> ArithParser<'a> {
    fn at_end(&self) -> bool {
        self.pos >= self.chars.len()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, text: &str) -> bool {
        self.skip_ws();
        let want: Vec<char> = text.chars().collect();
        if self.chars.len() - self.pos >= want.len()
            && self.chars[self.pos..self.pos + want.len()] == want[..]
        {
            self.pos += want.len();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: char) -> Result<(), String> {
        self.skip_ws();
        if self.peek() == Some(c) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("oczekiwano `{c}` w wyrażeniu arytmetycznym"))
        }
    }

    /// Miejsce docelowe przypisania / ++ / --: zmienna albo element tablicy.
    fn try_lvalue(&mut self) -> Option<LValue> {
        let save = self.pos;
        self.skip_ws();
        // $nazwa też może być celem? W bashu $(( $x = 1 )) nie działa,
        // ale $((x = 1)) tak. Goła nazwa albo nazwa[indeks].
        let name = self.read_name()?;
        self.skip_ws();
        if self.peek() == Some('[') {
            self.pos += 1;
            if self.shell.is_assoc(&name) {
                // ((map[klucz]++)): klucz tekstowy, nie wyrażenie.
                return match self.read_assoc_key() {
                    Some(key) => Some(LValue::AssocElem(name, key)),
                    None => {
                        self.pos = save;
                        None
                    }
                };
            }
            let index = match self.parse_assign() {
                Ok(v) => v,
                Err(_) => {
                    self.pos = save;
                    return None;
                }
            };
            if self.expect(']').is_err() {
                self.pos = save;
                return None;
            }
            Some(LValue::Elem(name, index))
        } else {
            Some(LValue::Var(name))
        }
    }

    fn read_name(&mut self) -> Option<String> {
        self.skip_ws();
        match self.peek() {
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let start = self.pos;
                while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
                    self.pos += 1;
                }
                Some(self.chars[start..self.pos].iter().collect())
            }
            _ => None,
        }
    }

    /// Klucz tablicy asocjacyjnej w arytmetyce: tekst do `]`, cytowanie
    /// zdejmowane, `$nazwa` rozwija się do wartości zmiennej.
    fn read_assoc_key(&mut self) -> Option<String> {
        self.skip_ws();
        let start = self.pos;
        while self.pos < self.chars.len() && self.chars[self.pos] != ']' {
            self.pos += 1;
        }
        if self.pos >= self.chars.len() {
            return None;
        }
        let raw: String = self.chars[start..self.pos].iter().collect();
        self.pos += 1; // ]
        let raw = raw.trim();
        let unquoted = raw
            .strip_prefix('"')
            .and_then(|r| r.strip_suffix('"'))
            .or_else(|| raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
            .unwrap_or(raw);
        if let Some(var) = unquoted.strip_prefix('$') {
            if crate::lexer::is_valid_name(var) {
                return Some(self.shell.get_var(var).unwrap_or("").to_string());
            }
        }
        Some(unquoted.to_string())
    }

    fn parse_assign(&mut self) -> Result<i64, String> {
        if self.recursion >= 128 {
            return Err("za głębokie zagnieżdżenie wyrażenia arytmetycznego".to_string());
        }
        self.recursion += 1;
        let result = self.parse_assign_inner();
        self.recursion -= 1;
        result
    }

    fn parse_assign_inner(&mut self) -> Result<i64, String> {
        // Najpierw spróbuj lvalue + operator przypisania; jak nie pasuje,
        // cofnij i parsuj zwykłe wyrażenie warunkowe.
        let save = self.pos;
        if let Some(lvalue) = self.try_lvalue() {
            self.skip_ws();
            for (op, kind) in [
                ("<<=", AssignOp::Shl),
                (">>=", AssignOp::Shr),
                ("+=", AssignOp::Add),
                ("-=", AssignOp::Sub),
                ("*=", AssignOp::Mul),
                ("/=", AssignOp::Div),
                ("%=", AssignOp::Mod),
                ("&=", AssignOp::And),
                ("|=", AssignOp::Or),
                ("^=", AssignOp::Xor),
            ] {
                if self.eat(op) {
                    let rhs = self.parse_assign()?;
                    let current = self.get_lvalue(&lvalue)?;
                    let value = apply_assign(kind, current, rhs)?;
                    self.set_lvalue(&lvalue, value);
                    return Ok(value);
                }
            }
            // Samo `=` (nie `==`).
            if self.peek() == Some('=') && self.peek_at(1) != Some('=') {
                self.pos += 1;
                let value = self.parse_assign()?;
                self.set_lvalue(&lvalue, value);
                return Ok(value);
            }
            self.pos = save;
        }
        self.parse_ternary()
    }

    fn parse_ternary(&mut self) -> Result<i64, String> {
        let cond = self.parse_or()?;
        self.skip_ws();
        if self.peek() == Some('?') {
            self.pos += 1;
            // Leniwa ocena gałęzi: parsujemy obie, ale skutki uboczne
            // niewybranej cofnęłyby przypisania — uproszczenie: oceniamy
            // tylko wybraną, drugą przeskakujemy tekstowo.
            if cond != 0 {
                let value = self.parse_assign()?;
                self.expect(':')?;
                self.skip_expr(SkipMode::Branch)?;
                Ok(value)
            } else {
                self.skip_expr(SkipMode::Branch)?;
                self.expect(':')?;
                self.parse_assign()
            }
        } else {
            Ok(cond)
        }
    }

    /// Przeskakuje wyrażenie bez oceniania (niewybrana gałąź `?:`, `&&`, `||`).
    /// `Branch` = cała gałąź ternary (zagnieżdżone `?:` liczone),
    /// `Operand` = operand `&&`/`||` (stop przed `&&`, `||`, `?`).
    fn skip_expr(&mut self, mode: SkipMode) -> Result<(), String> {
        let mut depth = 0i32;
        let mut ternary = 0i32;
        loop {
            self.skip_ws();
            match self.peek() {
                None => return Ok(()),
                Some('(') | Some('[') => {
                    depth += 1;
                    self.pos += 1;
                }
                Some(')') | Some(']') => {
                    if depth == 0 {
                        return Ok(());
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                Some('?') if depth == 0 => {
                    if mode == SkipMode::Operand {
                        return Ok(());
                    }
                    ternary += 1;
                    self.pos += 1;
                }
                Some(':') if depth == 0 => {
                    if ternary == 0 {
                        return Ok(());
                    }
                    ternary -= 1;
                    self.pos += 1;
                }
                Some(',') if depth == 0 => return Ok(()),
                Some('&') | Some('|')
                    if depth == 0
                        && mode == SkipMode::Operand
                        && self.peek_at(1) == self.peek() =>
                {
                    return Ok(());
                }
                Some(_) => {
                    self.pos += 1;
                }
            }
        }
    }

    fn parse_or(&mut self) -> Result<i64, String> {
        let mut value = self.parse_and()?;
        loop {
            if self.eat("||") {
                if value != 0 {
                    self.skip_expr(SkipMode::Operand)?;
                    value = 1;
                } else {
                    value = if self.parse_and()? != 0 { 1 } else { 0 };
                }
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_and(&mut self) -> Result<i64, String> {
        let mut value = self.parse_bitor()?;
        loop {
            // `&&`, ale nie pojedyncze `&` (bitowe) ani `&=`.
            self.skip_ws();
            if self.peek() == Some('&') && self.peek_at(1) == Some('&') {
                self.pos += 2;
                if value == 0 {
                    self.skip_expr(SkipMode::Operand)?;
                    value = 0;
                } else {
                    value = if self.parse_bitor()? != 0 { 1 } else { 0 };
                }
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_bitor(&mut self) -> Result<i64, String> {
        let mut value = self.parse_bitxor()?;
        loop {
            self.skip_ws();
            if self.peek() == Some('|')
                && self.peek_at(1) != Some('|')
                && self.peek_at(1) != Some('=')
            {
                self.pos += 1;
                value |= self.parse_bitxor()?;
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_bitxor(&mut self) -> Result<i64, String> {
        let mut value = self.parse_bitand()?;
        loop {
            self.skip_ws();
            if self.peek() == Some('^') && self.peek_at(1) != Some('=') {
                self.pos += 1;
                value ^= self.parse_bitand()?;
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_bitand(&mut self) -> Result<i64, String> {
        let mut value = self.parse_equality()?;
        loop {
            self.skip_ws();
            if self.peek() == Some('&')
                && self.peek_at(1) != Some('&')
                && self.peek_at(1) != Some('=')
            {
                self.pos += 1;
                value &= self.parse_equality()?;
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_equality(&mut self) -> Result<i64, String> {
        let mut value = self.parse_relational()?;
        loop {
            if self.eat("==") {
                let rhs = self.parse_relational()?;
                value = (value == rhs) as i64;
            } else if self.eat("!=") {
                let rhs = self.parse_relational()?;
                value = (value != rhs) as i64;
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_relational(&mut self) -> Result<i64, String> {
        let mut value = self.parse_shift()?;
        loop {
            if self.eat("<=") {
                let rhs = self.parse_shift()?;
                value = (value <= rhs) as i64;
            } else if self.eat(">=") {
                let rhs = self.parse_shift()?;
                value = (value >= rhs) as i64;
            } else if self.eat("<") {
                let rhs = self.parse_shift()?;
                value = (value < rhs) as i64;
            } else if self.eat(">") {
                let rhs = self.parse_shift()?;
                value = (value > rhs) as i64;
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_shift(&mut self) -> Result<i64, String> {
        let mut value = self.parse_additive()?;
        loop {
            if self.eat("<<") {
                let rhs = self.parse_additive()?;
                value = value.wrapping_shl(rhs as u32);
            } else if self.eat(">>") {
                let rhs = self.parse_additive()?;
                value = value.wrapping_shr(rhs as u32);
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_additive(&mut self) -> Result<i64, String> {
        let mut value = self.parse_multiplicative()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('+') if self.peek_at(1) != Some('+') && self.peek_at(1) != Some('=') => {
                    self.pos += 1;
                    value = value.wrapping_add(self.parse_multiplicative()?);
                }
                Some('-') if self.peek_at(1) != Some('-') && self.peek_at(1) != Some('=') => {
                    self.pos += 1;
                    value = value.wrapping_sub(self.parse_multiplicative()?);
                }
                _ => return Ok(value),
            }
        }
    }

    fn parse_multiplicative(&mut self) -> Result<i64, String> {
        let mut value = self.parse_power()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('*') if self.peek_at(1) != Some('*') && self.peek_at(1) != Some('=') => {
                    self.pos += 1;
                    value = value.wrapping_mul(self.parse_power()?);
                }
                Some('/') if self.peek_at(1) != Some('=') => {
                    self.pos += 1;
                    let rhs = self.parse_power()?;
                    if rhs == 0 {
                        return Err("dzielenie przez zero".to_string());
                    }
                    value = value.wrapping_div(rhs);
                }
                Some('%') if self.peek_at(1) != Some('=') => {
                    self.pos += 1;
                    let rhs = self.parse_power()?;
                    if rhs == 0 {
                        return Err("dzielenie przez zero".to_string());
                    }
                    value = value.wrapping_rem(rhs);
                }
                _ => return Ok(value),
            }
        }
    }

    fn parse_power(&mut self) -> Result<i64, String> {
        if self.recursion >= 128 {
            return Err("za głębokie zagnieżdżenie wyrażenia arytmetycznego".to_string());
        }
        self.recursion += 1;
        let result = self.parse_power_inner();
        self.recursion -= 1;
        result
    }

    fn parse_power_inner(&mut self) -> Result<i64, String> {
        // `**` wiąże mocniej niż jednoargumentowy minus: -2**2 == 4,
        // i jest prawostronne: 2**3**2 == 512.
        let base = self.parse_unary()?;
        self.skip_ws();
        if self.peek() == Some('*') && self.peek_at(1) == Some('*') {
            self.pos += 2;
            let exponent = self.parse_power()?;
            if exponent < 0 {
                return Err("ujemny wykładnik".to_string());
            }
            Ok(base.wrapping_pow(exponent as u32))
        } else {
            Ok(base)
        }
    }

    fn parse_unary(&mut self) -> Result<i64, String> {
        if self.recursion >= 128 {
            return Err("za głębokie zagnieżdżenie wyrażenia arytmetycznego".to_string());
        }
        self.recursion += 1;
        let result = self.parse_unary_inner();
        self.recursion -= 1;
        result
    }

    fn parse_unary_inner(&mut self) -> Result<i64, String> {
        self.skip_ws();
        match self.peek() {
            Some('-') if self.peek_at(1) == Some('-') => {
                self.pos += 2;
                let lvalue = self
                    .try_lvalue()
                    .ok_or_else(|| "oczekiwano zmiennej po --".to_string())?;
                let value = self.get_lvalue(&lvalue)? - 1;
                self.set_lvalue(&lvalue, value);
                Ok(value)
            }
            Some('+') if self.peek_at(1) == Some('+') => {
                self.pos += 2;
                let lvalue = self
                    .try_lvalue()
                    .ok_or_else(|| "oczekiwano zmiennej po ++".to_string())?;
                let value = self.get_lvalue(&lvalue)? + 1;
                self.set_lvalue(&lvalue, value);
                Ok(value)
            }
            Some('-') => {
                self.pos += 1;
                // -2**2 == (-2)**2 == 4, jak w bashu: minus wiąże
                // mocniej niż ** po stronie podstawy.
                let value = self.parse_unary()?;
                Ok(value.wrapping_neg())
            }
            Some('+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some('!') => {
                self.pos += 1;
                Ok((self.parse_unary()? == 0) as i64)
            }
            Some('~') => {
                self.pos += 1;
                Ok(!self.parse_unary()?)
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<i64, String> {
        // Przyrostkowe ++/-- tylko na zmiennej/elemencie tablicy.
        let save = self.pos;
        if let Some(lvalue) = self.try_lvalue() {
            self.skip_ws();
            if self.peek() == Some('+') && self.peek_at(1) == Some('+') {
                self.pos += 2;
                let old = self.get_lvalue(&lvalue)?;
                self.set_lvalue(&lvalue, old + 1);
                return Ok(old);
            }
            if self.peek() == Some('-') && self.peek_at(1) == Some('-') {
                self.pos += 2;
                let old = self.get_lvalue(&lvalue)?;
                self.set_lvalue(&lvalue, old - 1);
                return Ok(old);
            }
            self.pos = save;
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<i64, String> {
        self.skip_ws();
        match self.peek() {
            None => Err("brak wyrażenia".to_string()),
            Some('(') => {
                self.pos += 1;
                let value = self.parse_assign()?;
                // Operator przecinkowy: ((a=1, b=2)).
                let mut value = value;
                while self.eat(",") {
                    value = self.parse_assign()?;
                }
                self.expect(')')?;
                Ok(value)
            }
            Some('$') => {
                self.pos += 1;
                self.parse_dollar_primary()
            }
            Some(c) if c.is_ascii_digit() => self.parse_number(),
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let lvalue = self
                    .try_lvalue()
                    .ok_or_else(|| "zła nazwa zmiennej".to_string())?;
                self.get_lvalue(&lvalue)
            }
            Some(c) => Err(format!("nieoczekiwany znak w arytmetyce: {c}")),
        }
    }

    /// Po `$` w arytmetyce: nazwa, ${...}, $1, $?, $$, $#.
    fn parse_dollar_primary(&mut self) -> Result<i64, String> {
        match self.peek() {
            Some('(') => {
                // $(...) albo $((...)) wewnątrz arytmetyki: rozwijamy
                // tekstowo i parsujemy wynik jako liczbę/wyrażenie.
                let start = self.pos - 1; // znak $
                let mut depth = 0i32;
                let mut i = self.pos;
                while i < self.chars.len() {
                    match self.chars[i] {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                if i >= self.chars.len() {
                    return Err("brak ) w arytmetyce".to_string());
                }
                let text: String = self.chars[start..=i].iter().collect();
                self.pos = i + 1;
                let word =
                    crate::lexer::lex_fragment(&text).map_err(|e| e.message().to_string())?;
                let value = crate::expand::expand_word_single(self.shell, &word);
                self.value_to_int(&value)
            }
            Some('{') => {
                // ${nazwa}, ${arr[i]}, ${#arr[@]} — rozwijamy przez ekspansję
                // słowa i parsujemy wynik jako liczbę/wyrażenie.
                let start = self.pos - 1; // znak $
                let mut depth = 0i32;
                let mut i = self.pos;
                while i < self.chars.len() {
                    match self.chars[i] {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                if i >= self.chars.len() {
                    return Err("brak } w arytmetyce".to_string());
                }
                let text: String = self.chars[start..=i].iter().collect();
                self.pos = i + 1;
                let word =
                    crate::lexer::lex_fragment(&text).map_err(|e| e.message().to_string())?;
                let value = crate::expand::expand_word_single(self.shell, &word);
                self.value_to_int(&value)
            }
            Some(c) if c.is_ascii_digit() => {
                self.pos += 1;
                let index = c.to_digit(10).unwrap() as usize;
                let value = if index == 0 {
                    self.shell.arg0.clone()
                } else {
                    self.shell
                        .positional()
                        .get(index - 1)
                        .cloned()
                        .unwrap_or_default()
                };
                self.value_to_int(&value)
            }
            Some('?') => {
                self.pos += 1;
                Ok(self.shell.last_status as i64)
            }
            Some('$') => {
                self.pos += 1;
                Ok(std::process::id() as i64)
            }
            Some('#') => {
                self.pos += 1;
                Ok(self.shell.positional().len() as i64)
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let name = self.read_name().unwrap();
                // $arr[i] w arytmetyce bash traktuje jak ${arr[i]}.
                self.skip_ws();
                if self.peek() == Some('[') {
                    self.pos += 1;
                    if self.shell.is_assoc(&name) {
                        let key = self.read_assoc_key().ok_or("brak ] w arytmetyce")?;
                        return self.get_lvalue(&LValue::AssocElem(name, key));
                    }
                    let index = self.parse_assign()?;
                    self.expect(']')?;
                    return self.get_lvalue(&LValue::Elem(name, index));
                }
                self.get_lvalue(&LValue::Var(name))
            }
            _ => Err("złe $ w arytmetyce".to_string()),
        }
    }

    fn parse_number(&mut self) -> Result<i64, String> {
        let start = self.pos;
        // 0x.., 0.. (ósemkowa), baza#liczba, zwykła dziesiętna.
        if self.peek() == Some('0') && matches!(self.peek_at(1), Some('x') | Some('X')) {
            self.pos += 2;
            let digits_start = self.pos;
            while matches!(self.peek(), Some(c) if c.is_ascii_hexdigit()) {
                self.pos += 1;
            }
            let text: String = self.chars[digits_start..self.pos].iter().collect();
            if text.is_empty() {
                return Err("zła liczba szesnastkowa".to_string());
            }
            // Przepełnienie zawija się modulo 2^64 jak w bashu
            // (0xffffffffffffffff = -1), nie jest błędem.
            let mut value: i64 = 0;
            for c in text.chars() {
                value = value
                    .wrapping_mul(16)
                    .wrapping_add(c.to_digit(16).unwrap() as i64);
            }
            return Ok(value);
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '#' || c == '@' || c == '_')
        {
            self.pos += 1;
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        if let Some((base_text, digits)) = text.split_once('#') {
            let base: u32 = base_text
                .parse()
                .map_err(|_| format!("zła podstawa liczby: {text}"))?;
            if !(2..=64).contains(&base) {
                return Err(format!("zła podstawa liczby: {text}"));
            }
            let mut value: i64 = 0;
            for c in digits.chars() {
                let digit = digit_value(c)
                    .filter(|d| *d < base)
                    .ok_or_else(|| format!("zła cyfra w liczbie: {text}"))?;
                value = value.wrapping_mul(base as i64).wrapping_add(digit as i64);
            }
            return Ok(value);
        }
        if text.len() > 1 && text.starts_with('0') {
            // Ósemkowa; 08/09 to błąd jak w bashu. Przepełnienie
            // zawija się modulo 2^64 (01000000000000000000000 =
            // i64::MIN), więc `-9223372036854775808` też działa.
            let mut value: i64 = 0;
            for c in text.chars() {
                let digit = c
                    .to_digit(8)
                    .ok_or_else(|| format!("zła liczba ósemkowa: {text}"))?;
                value = value.wrapping_mul(8).wrapping_add(digit as i64);
            }
            return Ok(value);
        }
        if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("zła liczba: {text}"));
        }
        let mut value: i64 = 0;
        for c in text.chars() {
            value = value
                .wrapping_mul(10)
                .wrapping_add(c.to_digit(10).unwrap() as i64);
        }
        Ok(value)
    }

    fn get_lvalue(&mut self, lvalue: &LValue) -> Result<i64, String> {
        let text = match lvalue {
            LValue::Var(name) => self
                .shell
                .dynamic_var(name)
                .unwrap_or_else(|| self.shell.get_var(name).unwrap_or("").to_string()),
            LValue::AssocElem(name, key) => {
                let resolved = self.shell.resolve_name(name);
                self.shell
                    .assoc
                    .get(&resolved)
                    .and_then(|m| m.get(key))
                    .cloned()
                    .unwrap_or_default()
            }
            LValue::Elem(name, index) => {
                let index = resolve_index(self.shell, name, *index);
                match index {
                    Some(idx) => self
                        .shell
                        .arrays
                        .get(name)
                        .and_then(|a| a.get(&idx))
                        .cloned()
                        .unwrap_or_default(),
                    None => String::new(),
                }
            }
        };
        self.value_to_int(&text)
    }

    fn set_lvalue(&mut self, lvalue: &LValue, value: i64) {
        match lvalue {
            LValue::Var(name) => {
                let export = self.shell.exported.contains(name);
                self.shell.set_var(name, &value.to_string(), export);
            }
            LValue::Elem(name, index) => {
                if let Some(idx) = resolve_index(self.shell, name, *index) {
                    self.shell.set_array_elem(name, idx, &value.to_string());
                }
            }
            LValue::AssocElem(name, key) => {
                self.shell.set_assoc_elem(name, key, &value.to_string());
            }
        }
    }

    /// Wartość zmiennej jako liczba: pusta = 0, tekst = wyrażenie
    /// (nazwa innej zmiennej, `1+2`, ...), rekurencyjnie.
    fn value_to_int(&mut self, text: &str) -> Result<i64, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(0);
        }
        if let Ok(value) = trimmed.parse::<i64>() {
            return Ok(value);
        }
        eval_nested(self.shell, trimmed, self.depth + 1)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SkipMode {
    Branch,
    Operand,
}

enum LValue {
    Var(String),
    Elem(String, i64),
    AssocElem(String, String),
}

/// Indeks ujemny liczy od końca tablicy; poza zakresem daje None
/// (odczyt pusty, zapis pomijany — bash zgłasza błąd, my łagodniej).
pub fn resolve_index(shell: &Shell, name: &str, index: i64) -> Option<usize> {
    if index >= 0 {
        return Some(index as usize);
    }
    let len = shell.arrays.get(name).map(|a| a.len()).unwrap_or(0) as i64;
    // Dla rzadkiej tablicy bash liczy od największego indeksu + 1.
    let max = shell
        .arrays
        .get(name)
        .and_then(|a| a.keys().max().copied())
        .map(|m| m as i64 + 1)
        .unwrap_or(len);
    let resolved = max + index;
    if resolved >= 0 {
        Some(resolved as usize)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
enum AssignOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Shl,
    Shr,
    And,
    Or,
    Xor,
}

fn apply_assign(op: AssignOp, current: i64, rhs: i64) -> Result<i64, String> {
    Ok(match op {
        AssignOp::Add => current.wrapping_add(rhs),
        AssignOp::Sub => current.wrapping_sub(rhs),
        AssignOp::Mul => current.wrapping_mul(rhs),
        AssignOp::Div => {
            if rhs == 0 {
                return Err("dzielenie przez zero".to_string());
            }
            current.wrapping_div(rhs)
        }
        AssignOp::Mod => {
            if rhs == 0 {
                return Err("dzielenie przez zero".to_string());
            }
            current.wrapping_rem(rhs)
        }
        AssignOp::Shl => current.wrapping_shl(rhs as u32),
        AssignOp::Shr => current.wrapping_shr(rhs as u32),
        AssignOp::And => current & rhs,
        AssignOp::Or => current | rhs,
        AssignOp::Xor => current ^ rhs,
    })
}

fn digit_value(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        'a'..='z' => Some(c as u32 - 'a' as u32 + 10),
        'A'..='Z' => Some(c as u32 - 'A' as u32 + 36),
        '@' => Some(62),
        '_' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_str(expr: &str) -> i64 {
        let mut shell = Shell::new(false);
        eval(&mut shell, expr).unwrap()
    }

    #[test]
    fn basic_operators() {
        assert_eq!(eval_str("1 + 2 * 3"), 7);
        assert_eq!(eval_str("(1 + 2) * 3"), 9);
        assert_eq!(eval_str("10 / 3"), 3);
        assert_eq!(eval_str("10 % 3"), 1);
        assert_eq!(eval_str("2 ** 10"), 1024);
        assert_eq!(eval_str("2 ** 3 ** 2"), 512);
        assert_eq!(eval_str("-2 ** 2"), 4);
        assert_eq!(eval_str("1 << 4"), 16);
        assert_eq!(eval_str("255 >> 4"), 15);
        assert_eq!(eval_str("5 & 3"), 1);
        assert_eq!(eval_str("5 | 3"), 7);
        assert_eq!(eval_str("5 ^ 3"), 6);
        assert_eq!(eval_str("~0"), -1);
        assert_eq!(eval_str("!5"), 0);
        assert_eq!(eval_str("!0"), 1);
    }

    #[test]
    fn comparisons_logic_ternary() {
        assert_eq!(eval_str("3 > 2"), 1);
        assert_eq!(eval_str("3 <= 2"), 0);
        assert_eq!(eval_str("3 == 3"), 1);
        assert_eq!(eval_str("3 != 3"), 0);
        assert_eq!(eval_str("1 && 0"), 0);
        assert_eq!(eval_str("0 || 5"), 1);
        assert_eq!(eval_str("1 ? 10 : 20"), 10);
        assert_eq!(eval_str("0 ? 10 : 20"), 20);
        // Leniwa gałąź: dzielenie przez zero w niewybranej nie wybucha.
        assert_eq!(eval_str("1 ? 10 : 1 / 0"), 10);
        assert_eq!(eval_str("0 && 1 / 0"), 0);
        assert_eq!(eval_str("1 || 1 / 0"), 1);
    }

    #[test]
    fn variables_and_assignment() {
        let mut shell = Shell::new(false);
        shell.set_var("x", "5", false);
        assert_eq!(eval(&mut shell, "x + $x + ${x}").unwrap(), 15);
        assert_eq!(eval(&mut shell, "y = x * 2").unwrap(), 10);
        assert_eq!(shell.get_var("y"), Some("10"));
        assert_eq!(eval(&mut shell, "y += 3").unwrap(), 13);
        assert_eq!(eval(&mut shell, "y++").unwrap(), 13);
        assert_eq!(shell.get_var("y"), Some("14"));
        assert_eq!(eval(&mut shell, "++y").unwrap(), 15);
        assert_eq!(eval(&mut shell, "y--").unwrap(), 15);
        assert_eq!(eval(&mut shell, "--y").unwrap(), 13);
        assert_eq!(eval(&mut shell, "nie_ma_takiej + 1").unwrap(), 1);
        // Wartość zmiennej jako wyrażenie.
        shell.set_var("z", "1+2", false);
        assert_eq!(eval(&mut shell, "z * 10").unwrap(), 30);
    }

    #[test]
    fn arrays_and_numbers() {
        let mut shell = Shell::new(false);
        shell.set_array("a", vec!["10".into(), "20".into(), "30".into()]);
        assert_eq!(eval(&mut shell, "a[1] + a[-1]").unwrap(), 50);
        assert_eq!(eval(&mut shell, "a[0] = 7").unwrap(), 7);
        assert_eq!(eval(&mut shell, "a[1]++").unwrap(), 20);
        assert_eq!(eval(&mut shell, "0x10 + 010 + 2#101").unwrap(), 16 + 8 + 5);
        assert!(eval(&mut shell, "1 / 0").is_err());
        assert!(eval(&mut shell, "2 ** -1").is_err());
    }

    #[test]
    fn literals_wrap_like_bash() {
        let mut shell = Shell::new(false);
        assert_eq!(eval(&mut shell, "-9223372036854775808").unwrap(), i64::MIN);
        assert_eq!(eval(&mut shell, "9223372036854775808").unwrap(), i64::MIN);
        assert_eq!(eval(&mut shell, "18446744073709551616").unwrap(), 0);
        assert_eq!(eval(&mut shell, "0xffffffffffffffff").unwrap(), -1);
        assert_eq!(
            eval(&mut shell, "01000000000000000000000").unwrap(),
            i64::MIN
        );
        assert!(eval(&mut shell, "08").is_err());
        assert!(eval(&mut shell, "123abc").is_err());
    }
    #[test]
    fn deep_arithmetic_is_rejected_not_stack_overflow() {
        let mut shell = Shell::new(false);
        let expr = format!("{}1{}", "(".repeat(500), ")".repeat(500));
        assert!(eval(&mut shell, &expr).is_err());
        let expr = format!("{}1", "!".repeat(500));
        assert!(eval(&mut shell, &expr).is_err());
    }
}
