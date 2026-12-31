# Translations — tłumacze kodu w każdą stronę

Dwukierunkowe tłumacze między **Rustem, Pythonem, Kotlinem,
JavaScriptem (Node.js), C, C++ i Ruby**, w całości napisane w Rust,
zero zależności zewnętrznych. Programy mogą z nich korzystać jako
biblioteki i automatycznie tłumaczyć skrypty oraz programy napisane
w innym języku na Rust — i odwrotnie. Rdzeń jest offline:
nie potrzebuje sieci ani transportu Tor/HTTPS; sieć obsługują
programy, które go wołają (ZLOM, RDZA).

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
- `src/lib.rs` — API biblioteki, `src/main.rs` — CLI `translate`,
  `src/cli.rs` — wspólny CLI programów język2język, `src/bin/` — 56 programów.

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
- `break`/`continue` (Ruby: `next`), komentarze,
- listy i słowniki (literały, indeksowanie `xs[i]`/`d[k]`,
  przypisanie `xs[i] = v`), pętla po elementach
  (`for x in xs`, `xs.each do |x|`, `for (const x of xs)`),
- metody znane IR: `upper/lower/trim/split/join/replace/contains/
  starts_with/ends_with/append/pop/len/keys/values/sort/reverse/
  map/filter/sum/min/max/first/last/index_of/insert/remove_at/
  slice/capitalize/title/is_empty/get/has_key/repeat/any/all/
  each/find/count_of/abs/reduce` (nazwy źródłowe mapowane, np.
  `toUpperCase`, `upcase`, `strip`, `includes`, `select`, `fold`),
- klasy podstawowe: pola (z wartościami domyślnymi), jeden
  konstruktor, metody instancji i statyczne, dostęp/przypisanie
  pola, tworzenie obiektu składnią języka źródłowego
  (`Counter(5)`, `new Counter(5)`, `Counter.new(5)`,
  `Counter::new(5)`, literał struct w Rust); cel C dostaje
  `struct` + funkcje `Counter_new`/`Counter_inc(self, ...)`,
  a źródło C w tym kształcie jest składane z powrotem w klasę IR,
- domknięcia: `lambda`, funkcje zagnieżdżone, strzałki JS,
  `|x| ...` Rust, bloki/`->(x)` Ruby, `{ it * 2 }` Kotlin,
  `[&](x) { ... }` C++; przechwytują zmienne z otoczenia
  (Python: `global`/`nonlocal` regenerowane; funkcja zwracająca
  domknięcie działa w Rust/C++/JS/Python), metody wyższego rzędu
  `map/filter/any/all/find/reduce/each` przyjmują domknięcie
  albo nazwę funkcji,
- zakres jako wartość (`range(...)`, `0..n`, `0 until n`, krok),
  wycinki `xs[a:b]`, operator `in`/`not in`, wyrażenie warunkowe
  (`a if c else b`, `c ? a : b`, `if c { a } else { b }`),
- funkcje matematyczne `abs/sqrt/floor/ceil/round/pow/min/max`
  i konwersje `int/float/len`,
- wyjątki podstawowe: `try/except|catch|rescue/finally|ensure`,
  `raise/throw` (cele bez wyjątków: Rust handler i C dają jasny błąd).

Analiza typów IR: i64/f64/String/bool, listy z typem elementu,
słowniki z typami klucza i wartości, promocja int+float do float
(z rzutowaniem przy emisji do Rusta/Kotlin/C/C++), konkatenacja
stringów, typy zwracane funkcji i metod. Przy emisji do
Rusta/C/C++/Kotlin dokładane są adnotacje i `let mut`/`var` tam,
gdzie zmienna jest przypisywana; do języków dynamicznych typy są
zdejmowane. Parametry bez znanego typu dostają typ całkowity.

Translator nie oznacza pełnej kompatybilności języków. Macierz
zgodności (konstrukcja × cel) w skrócie:

| konstrukcja | rust | py | node | kotlin | c | cpp | ruby |
|---|---|---|---|---|---|---|---|
| zmienne, if/while/for-range, funkcje | tak | tak | tak | tak | tak | tak | tak |
| listy, indeks, for-each, append | tak | tak | tak | tak | nie | tak | tak |
| słowniki | tak | tak | tak | tak | nie | tak | tak |
| metody stringów/list (rozszerzone) | tak | tak | tak | tak | nie | tak | tak |
| try/except + throw | nie* | tak | tak | tak | nie | tak | tak |
| klasy podstawowe (pola/ctor/metody/static) | tak | tak | tak | tak | częściowo** | tak | tak |
| domknięcia (też przechwytujące) | tak | tak | tak | tak | częściowo*** | tak | tak |
| dziedziczenie, importy, async, generyki | nie | nie | nie | nie | nie | nie | nie |

*Rust: `throw` to `panic!`, handler try/except daje jasny błąd
(użyj Result). **C: klasa to `struct` + funkcje, bez pól
listowych/słownikowych. ***C: tylko domknięcie bez przechwycenia
przypisane do zmiennej (hoistowana funkcja); przechwytujące daje
jasny błąd. Błędy tłumaczenia mają linię, kolumnę i nazwę
konstrukcji. Testy zgodności wyników (`tests/conformance.rs`)
wykonują korpus programów po tłumaczeniu i porównują stdout.

## Programy język2język

Oprócz `translate` crate buduje 56 osobnych programów, po jednym na
każdą uporządkowaną parę języków (8 języków, każdą stronę). Nazwa to
`<z>2<na>` w krótkich nazwach: `py` = Python, `node` = JavaScript,
reszta bez skrótów (`rust`, `kotlin`, `c`, `cpp`, `ruby`).
Aliasów `python2rust`/`js2rust` nie ma — kanoniczne są `py` i `node`.

    c2cpp c2kotlin c2node c2py c2ruby c2rust
    cpp2c cpp2kotlin cpp2node cpp2py cpp2ruby cpp2rust
    kotlin2c kotlin2cpp kotlin2node kotlin2py kotlin2ruby kotlin2rust
    node2c node2cpp node2kotlin node2py node2ruby node2rust
    py2c py2cpp py2kotlin py2node py2ruby py2rust
    ruby2c ruby2cpp ruby2kotlin ruby2node ruby2py ruby2rust
    rust2c rust2cpp rust2kotlin rust2node rust2py rust2ruby

Każdy działa tak samo:

py2rust [plik] [-o wyjście]
py2rust [plik] --run [-- argumenty-programu...]
cat skrypt.py | py2rust
rust2py program.rs -o program.py

Bez pliku czyta stdin, bez `-o` pisze stdout. `--help` pokazuje
kierunek i przykład, `--version` wersję. Kody wyjścia: 0 ok,
1 błąd tłumaczenia/uruchomienia, 2 błąd użycia.

`--run` tłumaczy i od razu uruchamia wynik w języku docelowym:
Rust przez `rustc`, Python przez `python3`, JavaScript przez `node`,
Ruby przez `ruby`, C przez `cc`, C++ przez `c++` — brak programu
w PATH daje jasny błąd. Dla Kotlina `--run` nie jest obsługiwane
(brak zakładanego `kotlinc`): przetłumacz do pliku i skompiluj
ręcznie. Kompilacja odbywa się w prywatnym katalogu tymczasowym 0700.

Instalacja wszystkich programów naraz:

cargo install --path Translations
# albo:
sh Translations/scripts/install.sh ~/.local/bin

W powłoce ZLOM te komendy uruchamiają się też automatycznie przy
konflikcie języka: `./skrypt.py`, `skrypt.py`, `zlom skrypt.py`
i `source skrypt.py` same wołają odpowiednik `py2rust --run`
(szczegóły w README głównym repo).

## Bezpieczeństwo

Tłumaczenie niezaufanego kodu nie powinno wywracać tłumacza ani
wstrzykiwać kodu do wyniku: limity rozmiaru źródła (2 MiB) i
zagnieżdżenia (32), kontekstowe escapowanie stringów/interpolacji
(f-string, template literal, `printf`, Kotlin `$`, Ruby `#{`),
czyszczenie komentarzy, przemianowanie słów kluczowych języka
docelowego, `-o` bez podążania za symlinkiem (nowy plik 0600),
`--run` w losowym katalogu 0700 i bez binarek z bieżącego katalogu
przez PATH. Szczegóły i granice: `docs/audit.md`. Uwaga: `--run`
wykonuje kod z prawami użytkownika — to nie jest sandbox.

## Uczciwe limity v0.4.0

- Tylko powyższy podzbiór. Klasy są podstawowe: brak
  dziedziczenia, interfejsów/traitów, widoczności (pola/metody
  C++ wychodzą publiczne, Ruby zawsze `attr_accessor`),
  przeciążeń i parametrów domyślnych, destruktorów, metaklas,
  operatorów własnych. Brak importów i modułów, async, wskaźników
  i zarządzania pamięcią, makr, generyków. Listy/słowniki/metody
  nie działają dla celu C.
- Nazwy metod stdlib są zarezerwowane przez nazwę i liczbę
  argumentów: własna metoda o tej samej nazwie i arności co
  stdlib będzie potraktowana jako stdlib.
- Typy pól/metod są wnioskowane z adnotacji, wartości domyślnych
  i literałów w miejscach wywołań; nieznany typ to int, więc
  niejednoznaczny program może nie przejść typów w celach
  typowanych. Pole typu domknięcie nie działa dla celu Rust.
- Domknięcie wieloinstrukcyjne jako wartość (argument) nie działa
  dla celu Python — przypisz je do zmiennej (zagnieżdżony `def`).
  Wczesny `return` w domknięciu nie działa dla celu Kotlin.
  Semantyka przechwycenia różni się między językami (referencja,
  `move` w Rust dla zwracanego domknięcia, kopia w C++ dla
  zwracanego domknięcia).
- `first`/`last`/`find`/`get`/`index_of` przy pustej liście albo
  braku klucza/elementu zachowują się jak język docelowy
  (panic/undefined/nil/None/-1). `slice` na stringu używa
  indeksów języka docelowego (Rust: bajty, może panikować poza
  ASCII). `capitalize`/`title` są proste/ASCII w kilku celach.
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


## MOULD

MOULD jest ósmym językiem Translations: frontend `.mould` -> IR
(składnia nawiasów kwadratowych, kształty `mould`, manifest
i capability w źródle, walidacja typów i uprawnień, moduły plikowe
`import`/`use` z przestrzenią nazw i generyki użytkownika
`fn ident[T][x: T]` monomorfizowane przed IR, więc działają dla
każdego języka docelowego; programy `mould2*` z pliku rozwiązują
importy względem katalogu pliku, API `translate_mould_file` /
`translate_mould_with_modules`) oraz backend
IR -> `.mould` (klasy bez metod emitowane jako kształty `mould`,
capability wykryte z wywołań trafiają do manifestu w źródle).
14 nowych programów: `mould2rust`, `mould2py`, `mould2kotlin`,
`mould2node`, `mould2c`, `mould2cpp`, `mould2ruby` i odwrotnie
`rust2mould`, `py2mould`, `kotlin2mould`, `node2mould`, `c2mould`,
`cpp2mould`, `ruby2mould`. Razem 56 programów język2język.
Ograniczenia celu C (listy/słowniki/for-each) dotyczą też
`mould2c`; `--run` dla celu MOULD woła `mouldc run`.

## Bezpieczeństwo i Windows

- Emit do MOULD waliduje IR tak jak pozostałe języki; komentarze
  i znaki sterujące w stringach nie wstrzykują kodu (`\u{...}`).
- Nazwy helperów/builtinów języków docelowych (np. Kotlin
  `mutableListOf`, C `malloc`, Python `__import__`) są
  zarezerwowane: zmienne użytkownika dostają sufiks `_`.
- Wywołania capability MOULD (`read_file` itd.) dostają helpery
  tylko w celu Rust; dla innych języków tłumaczenie kończy się
  jasnym błędem zamiast gołym wywołaniem. Własna funkcja
  `read_file` nie dopisuje uprawnienia `fs_read` do manifestu.
- `--run` przekazuje argumenty też do celu MOULD i nie przekazuje
  `SWAPSRV_TOKEN`/`SWAPSRV_SIGN_KEY` do uruchamianego kodu.
- Windows (`x86_64-pc-windows-gnu`): kompiluje się; `--run`
  szuka programów z `.exe` w absolutnych wpisach PATH, binarka
  tymczasowa ma `.exe`, prawa 0700/0600 katalogu/pliku kodu są
  uniksowe (na Windows chroni losowa nazwa i atomowe utworzenie).
