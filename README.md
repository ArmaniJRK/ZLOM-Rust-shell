# ZLOM — powłoka w Rust

ZLOM to powłoka w stylu bash/sh, w całości napisana w Rust.
Zero zależności zewnętrznych — jedyny wyjątek to własny crate
`translations` z tego repozytorium (`Translations/`, builtin
`translate`), więc budowanie `Programs/zlom` wymaga katalogu
`Translations/` w repo. Sygnały, grupy procesów i termios idą przez
własne FFI do libc (`Programs/zlom/src/sys.rs`), bez crate'a `libc` —
buduje się offline wszędzie, gdzie jest cargo (Linux, Termux).

Kod mieszka w katalogu `Programs/zlom/`.

## Budowanie i uruchamianie

W Termuxie albo na dowolnym Linuxie:

cd Programs/zlom
cargo build --release
./target/release/zlom

Tryby pracy:

- `zlom` — tryb interaktywny (REPL) z własnym edytorem linii:
  strzałki, historia góra/dół, Ctrl-A/E/K/U/W/L, Home/End/Delete,
  Tab dopełnia komendy (builtiny, funkcje, aliasy, PATH) i ścieżki
  plików (drugi Tab listuje kandydatów), Ctrl-C anuluje linię,
  Ctrl-D na pustej linii kończy. Kontynuacje wielolinijkowe z PS2.
  Przy starcie wczytuje `~/.zlomrc` (patrz Bezpieczeństwo).
- `zlom -c "komenda" [nazwa [argumenty]]` — wykonaj jedną komendę.
- `zlom skrypt.zlom [argumenty]` — wykonaj skrypt.
- `zlom --unsafe` — wyłącz strażnika destrukcyjnych komend.
- `zlom --help`, `zlom --version`.

Kod wyjścia to status ostatniej wykonanej komendy.
Historia REPL zapisuje się do `~/.zlom_history` (0600, limit
`ZLOM_HISTSIZE`, domyślnie 1000) i wczytuje przy starcie;
`history`, `!!`, `!n` działają jak w bashu.

Testy:

cd Programs/zlom
cargo test

## Co działa w v0.2.0

- Język: funkcje (local, return, rekurencja), `for`/`while`/`until`/
  `select`, `if`/`case`, podstawianie komend `$(...)` i procesów
  `<(...)`, arytmetyka `$((...))` i `((...))`, tablice, parametry
  pozycyjne, heredoc/herestring, `[[ ... ]]`, `printf`, `read`,
  `set -e/-u/-x`, `set -o pipefail`, konstrukcje wielolinijkowe.
- Słowa z cytatami i escape'ami, komentarze, ekspansja `$VAR`,
  `${VAR...}`, `$?`, `$$`, `$!`, tylda, dzielenie na pola,
  glob `* ? [...]` we wszystkich składnikach ścieżki oraz `**`.
- Operatory: `|`, `|&`, przekierowania `> >> < 2> 2>> &> <>`,
  `;`, `&&`, `||`, tło `&`, negacja `!`.
- Job control: interaktywna powłoka ignoruje SIGINT/SIGTSTP/
  SIGTTIN/SIGTTOU, dzieci dostają domyślne dyspozycje i własne
  grupy procesów, terminal przechodzi do zadania pierwszoplanowego
  (tcsetpgrp). Ctrl-C zabija komendę, nie powłokę; Ctrl-Z zatrzymuje
  zadanie (`jobs` pokazuje Running/Stopped/Done), `bg` wznawia
  w tle, `fg` przywraca na pierwszy plan, powiadomienia o stanie
  zadań przed promptem.
- Builtiny: cd, pwd, echo, export, unset, env, set, exit, help,
  history, alias/unalias (alias z tej samej linii działa po `;`),
  source/., true, false, test/[, which, type, jobs, fg, bg, wait,
  kill (wbudowany, kill(2), też %zadanie = cała grupa), disown,
  pushd/popd/dirs, local/declare/typeset/readonly, shift, return,
  break/continue, let, read, printf, mapfile, umask, eval, exec,
  command, builtin, time, hash, trap (EXIT/INT), translate.
  Builtiny działają też w potoku i z przekierowaniem.
- `translate`: tłumaczenie kodu Rust/Python/Kotlin/JavaScript/C/
  C++/Ruby przez crate `Translations`:
  `translate plik.py` (do Rusta), `translate --to python plik.rs`,
  stdin z `--from`, `-o plik`, oraz `translate --run plik.py [args]`
  — tłumaczy do Rusta, kompiluje rustc-em w prywatnym katalogu
  tymczasowym (0700) i uruchamia z argumentami, propagując kod
  wyjścia. Szczegóły: `translate --help`, `Translations/README.md`.
- Komendy zewnętrzne przez PATH; nieznaleziona = 127, brak
  uprawnień = 126.

Przykłady:

echo witaj $USER | tr a-z A-Z
for i in 1 2 3; do echo $i; done
x=$(echo podstawienie); echo $((6*7))
sleep 5 & jobs; fg
translate --run program.py

## Auto-tłumaczenie przy konflikcie języka

Komendy język2język (`py2rust`, `rust2py`, ... — 42 programy
z `Translations/`, każdą stronę) uruchamiają się automatycznie,
gdy występuje konflikt języka, to znaczy gdy bezpośrednio
uruchamiasz plik obcego języka:

./skrypt.py
skrypt.py
zlom skrypt.py
source skrypt.py

Powłoka sama woła odpowiednik `py2rust --run`: tłumaczy do Rusta,
kompiluje rustc-em w prywatnym katalogu tymczasowym i uruchamia,
z argumentami i kodem wyjścia. Rozszerzenia: `.py .rb .js .kt .kts
.c .cpp .cc .cxx` (też `.rs`). Wyjątek: plik z shebangiem własnego
interpretera obecnego w PATH (np. `#!/usr/bin/env python3`)
uruchamia się natywnie tym interpreterem. Wyłączenie:
`ZLOM_NO_AUTOTRANSLATE=1` — wtedy jasny błąd z podpowiedzią
ręcznej komendy. `source` pliku obcego języka uruchamia go
w podprocesie (zmienne powłoki się nie zmieniają). Gdy komendy
nie ma, ale w bieżącym katalogu albo PATH istnieje plik o tej
nazwie z obcym rozszerzeniem, powłoka podpowiada dokładną
komendę, ale sama nie uruchamia — auto-uruchomienie tylko dla
jawnie wskazanego pliku. W tle (`&`) auto-tłumaczenie nie działa.

## Bezpieczeństwo

Strażnik to pas bezpieczeństwa, nie piaskownica: powłoka nie potrafi
odizolować programów, które uruchamia, a strażnik widzi tylko prostą
komendę po ekspansji — nie wnętrze skryptów ani cudzych programów.

- Strażnik destrukcyjnych komend: `rm -rf /`, `rm -rf ~`, `rm -rf /*`,
  `rm -rf .` w domu/korzeniu, `mkfs*`, `dd of=/dev/...`, bomba
  forkowa `:(){ :|:& };:`, `chmod -R 777 /`, przekierowanie
  `> /dev/sdX|nvme...`. Interaktywnie pyta tak/nie; w skrypcie
  ostrzega na stderr i wykonuje, chyba że `ZLOM_STRICT=1` (odmowa).
  `ZLOM_UNSAFE=1` albo `--unsafe` wyłącza. `rm -rf ./build` przechodzi.
- `~/.zlom_history` zawsze 0600. `~/.zlomrc` wykonywany tylko, gdy
  należy do Ciebie i nie jest zapisywalny dla grupy/innych —
  inaczej ostrzeżenie i pominięcie.
- `translate --run`: prywatny katalog tymczasowy 0700 o
  nieprzewidywalnej nazwie, pliki O_EXCL 0600, ostrzeżenie, że
  przetłumaczony kod działa z Twoimi uprawnieniami.
- PATH z pustym wpisem albo `.`: ostrzeżenie przy starcie
  interaktywnym; wyszukiwanie komend (which/type/dopełnianie)
  nigdy nie bierze ich po cichu z bieżącego katalogu.
- Podstawienia komend i potoki używają pipe(2), nie plików
  tymczasowych; jedyne pliki tymczasowe (historia, translate)
  powstają jako O_EXCL 0600.
- `set -u` (błąd przy nieustawionej zmiennej) i `set -e` (wyjście
  przy błędzie) działają; w skryptach warto włączyć oba.

## Uczciwe limity v0.2.0

- Brak tablic asocjacyjnych (`declare -A`), koprocesów, extglob
  (`@(...)` itd.); `BASH_REMATCH` zawiera tylko całe dopasowanie,
  bez grup przechwytujących.
- `trap` tylko EXIT i INT; trap INT działa między komendami
  (nie przerywa builtina/funkcji w trakcie), w edytorze linii
  Ctrl-C anuluje linię bez uruchamiania trapa.
- `read -s` przyjmowane, ale echo terminala nie jest wyłączane;
  `read -t` przyjmowane, timeout nieegzekwowany.
- Alias rozwija się na początku segmentu (po `;` i nowej linii),
  nie po `&&`/`||`/`|` w tej samej linii.
- Job control: konstrukcja złożona/builtin na pierwszym planie
  działa w procesie powłoki — Ctrl-Z jej nie zatrzyma (zatrzymują
  się komendy zewnętrzne i zadania z forka). Dopełnianie liczy
  szerokość znaku jako 1 (znaki szerokie mogą rozjechać kursor).
- `translate` obsługuje podzbiór języków (zmienne, wyrażenia,
  printy, if/else, while, pętle zakresowe, funkcje); reszta daje
  jasny błąd z numerem linii. `--run` wymaga rustc ($RUSTC/PATH).

## Struktura

- `Programs/zlom/src/main.rs` — tryby pracy, REPL, prompt, historia.
- `Programs/zlom/src/editor.rs` — edytor linii i dopełnianie Tab.
- `Programs/zlom/src/sys.rs` — FFI: sygnały, grupy procesów, termios.
- `Programs/zlom/src/guard.rs` — strażnik bezpieczeństwa.
- `Programs/zlom/src/history_file.rs` — trwała historia 0600.
- `Programs/zlom/src/translate_cmd.rs` — builtin `translate`.
- `Programs/zlom/src/lexer.rs` — tokenizacja, cytaty, `$...`.
- `Programs/zlom/src/parser.rs` — gramatyka komend.
- `Programs/zlom/src/expand.rs` — tylda, zmienne, dzielenie na pola, glob.
- `Programs/zlom/src/builtins.rs` — komendy wbudowane.
- `Programs/zlom/src/exec.rs` — potoki, przekierowania, zadania, procesy.
- `Programs/zlom/src/shell.rs` — stan powłoki i zadań.
- `Programs/zlom/tests/integration.rs` — testy end-to-end binarki.
- `Translations/` — tłumacze kodu (biblioteka + CLI `translate`).

## Licencja

MIT, patrz `LICENSE`.
