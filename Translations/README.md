# Translations — tłumacze kodu w każdą stronę

Dwukierunkowe tłumacze między **Rustem, Pythonem, Kotlinem,
JavaScriptem (Node.js), C, C++ i Ruby**, w całości napisane w Rust,
zero zależności zewnętrznych. Programy mogą z nich korzystać jako
biblioteki i automatycznie tłumaczyć skrypty oraz programy napisane
w innym języku na Rust — i odwrotnie.

## Architektura

Wspólna reprezentacja pośrednia (IR) obsługiwanego podzbioru języków.
Każdy język ma frontend (kod źródłowy -> IR) i backend (IR -> kod
źródłowy), więc N języków wymaga 2N konwerterów, a nie N² — i każda
para działa, także Python -> Ruby bez udziału Rusta.

- `src/ir.rs` — reprezentacja pośrednia.
- `src/lexer.rs`, `src/parser.rs` — wspólny lekser i parser wyrażeń.
- `src/python.rs`, `src/ruby.rs`, `src/brace.rs` — frontendy
  (brace obsługuje Rust/Kotlin/JS/C/C++).
- `src/emit.rs` — backendy wszystkich języków.
- `src/lib.rs` — API biblioteki, `src/main.rs` — CLI `translate`.

## CLI

cd Translations
cargo build --release
./target/release/translate --from python --to rust skrypt.py
./target/release/translate --to python program.rs -o program.py
cat skrypt.rb | ./target/release/translate --from ruby --to rust
./target/release/translate --list

Bez pliku czyta stdin, bez `-o` pisze stdout. Język źródłowy można
pominąć, gdy plik ma znane rozszerzenie; docelowy domyślnie `rust`.

## API dla programów

```rust
use translations::{translate, to_rust, Language};

let rust = to_rust("x = 40 + 2\nprint(x)\n", Language::Python)?;
let python = translate(&rust, Language::Rust, Language::Python)?;
```

`translate(source, from, to)` działa dla każdej pary języków.
`parse(source, from)` i `generate(program, to)` dają dostęp do IR.

## Obsługiwany podzbiór

We wszystkich językach, w każdą stronę:

- zmienne i przypisania (`=`, `+=`, `-=`, `*=`, `/=`, `%=`),
  literały int/float/string/bool,
- wyrażenia arytmetyczne, porównania i logiczne, `**`, `//`,
- wypisywanie: `print`/`println!`/`console.log`/`puts`/`printf`/
  `std::cout`,
- interpolacja stringów: f-string, template literal, `#{...}`,
  `$x`/`${...}`, `format!`/`println!` z `{}`,
- `if`/`else` (też `elif`/`elsif`), `while`,
- pętle zakresowe: `range(...)`, `0..n`, `0 until n`,
  `for (i = 0; i < n; i++)`, `(0...n).each do |i|`, z krokiem,
- funkcje z parametrami, `return`, wywołania funkcji,
- `break`/`continue` (Ruby: `next`), komentarze.

Typy są wnioskowane prosto (i64/f64/String/bool): przy emisji do
Rusta/C/C++/Kotlin dokładane są adnotacje i `let mut`/`var` tam,
gdzie zmienna jest przypisywana; do języków dynamicznych typy są
zdejmowane. Parametry bez znanego typu dostają typ całkowity.

## Uczciwe limity v0.1.0

- Tylko powyższy podzbiór. Brak klas/OOP, importów i modułów,
  async, wskaźników i zarządzania pamięcią, makr, tablic/list
  i słowników, indeksowania, wywołań metod (poza znanymi printami
  i konwersjami `to_string`/`str`), domknięć, wyjątków, generyków.
- Nieobsługiwana konstrukcja daje jasny błąd z numerem linii
  i nazwą konstrukcji, zamiast cichego błędnego tłumaczenia.
- Konkatenacja stringów przez `+` nie działa dla celu C;
  interpolacja poza `printf` też nie (C nie ma stringów).
- Semantyka liczb: int to i64/`long long`/`Int`, float to
  f64/`double`/`Double`; przepełnienia i precyzja mogą się różnić
  od języka źródłowego. Dzielenie `/` na intach zostaje całkowite
  tam, gdzie język docelowy tak działa.
- Komentarze są zachowywane jako osobne linie; komentarze
  w tej samej linii co kod lądują przed następną instrukcją.

## Testy

cd Translations
cargo test
