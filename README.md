# ZLOM — powłoka w Rust

ZLOM to powłoka w stylu bash/sh, w całości napisana w Rust.
Zero zależności zewnętrznych — tylko biblioteka standardowa,
więc buduje się offline wszędzie, gdzie jest cargo.

Kod mieszka w katalogu `Programs/zlom/`.

## Budowanie i uruchamianie

W Termuxie albo na dowolnym Linuxie:

cd Programs/zlom
cargo build --release
./target/release/zlom

Tryby pracy:

- `zlom` — tryb interaktywny (REPL), prompt pokazuje katalog
  i status ostatniej komendy, gdy jest niezerowy.
  Przy starcie wczytuje `~/.zlomrc`, jeśli istnieje.
- `zlom -c "komenda"` — wykonaj jedną komendę.
- `zlom skrypt.zlom` — wykonaj skrypt.
- `zlom --help`, `zlom --version`.

Kod wyjścia to status ostatniej wykonanej komendy.

Testy:

cd Programs/zlom
cargo test

## Co działa w v0.1.0

- Słowa z apostrofami, cudzysłowem i escape'ami `\`, komentarze `#`.
- Ekspansja zmiennych `$VAR`, `${VAR}`, `$?` (status), `$$` (PID),
  tylda `~`, dzielenie niecytowanych wyników na pola.
- Glob `*`, `?`, `[...]` (posortowane, brak dopasowania = literalnie, jak w sh).
- Przypisania `VAR=wartość` — do sesji albo tylko przed komendą.
- Operatory: potok `|`, przekierowania `>` `>>` `<` `2>` `2>>`,
  sekwencja `;`, `&&`, `||`, tło `&` (wypisuje `[id] pid`).
- Komendy zewnętrzne przez PATH; nieznaleziona = status 127,
  brak uprawnień = 126.
- Komendy wbudowane: `cd` (też `-` i `~`), `pwd`, `echo` (`-n`, `-e`),
  `export`, `unset`, `env`, `set`, `exit`, `help` (też `help cd`),
  `history` z ekspansją `!!` i `!n`, `alias`/`unalias`,
  `source`/`.`, `true`, `false`, `test`/`[ ... ]`
  (`-e -f -d -z -n = != -eq -ne -lt -le -gt -ge !`),
  `which`, `type`, `jobs`, `fg`, `wait`, `kill`.
- Builtiny działają też w potoku i z przekierowaniem.
- Historia sesji w pamięci, aliasy, `~/.zlomrc` przy starcie interaktywnym.

Przykłady:

echo witaj $USER | tr a-z A-Z
X=zlom; echo $X ${X}!
grep -r TODO . > wynik.txt 2> bledy.txt
cd ~/projekty && ls *.rs || echo brak
sleep 5 & jobs; wait; echo gotowe
alias ll='ls -la'

## Uczciwe limity v0.1.0

- Brak kontroli zadań terminala (job control): Ctrl-C w REPL
  zabija powłokę, bo bez crate'a libc nie da się przechwycić SIGINT.
  Brak Ctrl-Z / zawieszania procesów.
- Brak dopełniania Tab, brak edycji linii poza tym, co daje terminal,
  historia tylko w pamięci sesji (nie zapisuje się do pliku).
- Brak funkcji, pętli (`for`/`while`), `if`, `case`, podstawiania
  komend `$(...)`, arytmetyki `$((...))`, tablic i parametrów pozycyjnych.
  Skrypt to jedna komenda na linię.
- Glob tylko w ostatnim składniku ścieżki (`*.rs`, `src/*.rs` działa,
  `*/main.rs` nie).
- Builtin w potoku nie czyta stdin (echo/test go ignorują);
  `kill` deleguje do zewnętrznego `/bin/kill` albo `kill` z PATH.
- Alias zdefiniowany w linii działa od następnej linii, jak w bashu.

## Struktura

- `Programs/zlom/src/main.rs` — tryby pracy, REPL, prompt, historia.
- `Programs/zlom/src/lexer.rs` — tokenizacja, cytaty, `$...`.
- `Programs/zlom/src/parser.rs` — gramatyka komend.
- `Programs/zlom/src/expand.rs` — tylda, zmienne, dzielenie na pola, glob.
- `Programs/zlom/src/builtins.rs` — komendy wbudowane.
- `Programs/zlom/src/exec.rs` — potoki, przekierowania, tło, procesy.
- `Programs/zlom/src/shell.rs` — stan powłoki.
- `Programs/zlom/tests/integration.rs` — testy end-to-end binarki.

## Translations

W katalogu `Translations/` mieszkają dwukierunkowe tłumacze kodu
między Rustem, Pythonem, Kotlinem, JavaScriptem (Node.js), C, C++
i Ruby — biblioteka Rust plus CLI `translate`, z których programy
mogą automatycznie tłumaczyć skrypty na Rust i odwrotnie.
Szczegóły: `Translations/README.md`.

## Licencja

MIT, patrz `LICENSE`.
