# ZLOM — powłoka w Rust

ZLOM to powłoka w stylu bash/sh, w całości napisana w Rust.
Sama powłoka ma zero zależności zewnętrznych — jedyny wyjątek to
własne crate'y z tego repozytorium (`translations` z `Translations/`
i `mould`), więc budowanie `Programs/zlom` wymaga tych katalogów
w repo. To niezależność samej powłoki, nie całej platformy:
pozostałe komponenty mają własne wymagania (RDZA/COLA jako jedyna
ma crate'y z crates.io, inne programy narzędzia opcjonalne per
funkcja) — pełna lista w [DEPENDENCIES.md](DEPENDENCIES.md). Sygnały, grupy procesów i termios idą przez
własne FFI do libc (`Programs/zlom/src/sys.rs`), bez crate'a `libc` —
buduje się offline wszędzie, gdzie jest cargo (Linux, Termux).


## Programy w repozytorium

- `Programs/zlom` — powłoka ZLOM 0.6.0-alpha.2 (powłoka logowania `-l`/`--login`, jak Termux po `chsh`) (inteligentne podpowiedzi,
  multiplekser mux, sandbox full/limits/off, Plugin API 2.0,
  Doctor/Watch/Session/Sysmon).
- `Translations/` — tłumacze kodu 0.4.0, 56 programów język2język,
  wspólny IR, analiza typów, testy zgodności wyników.
- `Programs/rdza` — RDZA 0.7.0-alpha.1, menedżer pakietów jak apt/pkg,
  archiwa .deb/.tar.*/.zip/.rpm/.apk i inne, autopsy i meth
  (analiza metadata), program COLA w miejscu cargo/make.
- `Programs/mould` — MOULD 0.1.1, język programowania środowiska:
  pliki `.mould`, kompilator `mouldc` do Rusta przez IR Translations,
  kształty `mould` formowane w structy/klasy, capability deklarowane
  w kodzie, manifest `.rdza` w źródle
- `Programs/swapsrv` — SWAPSRV, dwukierunkowy serwer modułów
  (put/get), nikto-audyt i burp proxy-audyt własnego serwera.
- `Programs/zlom-edit` — ZLOM-EDIT, edytor tekstu i kodu TUI,
  kolorowanie składni wielu języków, integracja MOULD i Rust.
- `Programs/zlom-proc` — ZLOM-PROC, menedżer procesów: drzewo,
  priorytety nice/renice, kontrola usług.
- `Programs/zlom-db` — ZLOM-DB, lokalna baza: konfiguracja,
  historia operacji, rejestr usług, dane aplikacji.
- `Programs/zlom-dev` — ZLOM-DEV, centrum programistyczne: git,
  kompilacja i testy Rust, diagnostyka, integracja RDZA/COLA.
- `Programs/zlom-ai` — ZLOM-AI 0.2.2, offline lokalny asystent
  i aplikacja audytująca, opcjonalna lokalna ollama tylko
  loopback; testy offline modułów i aplikacji testowych, audyt
  łączny programów + ClamAV/auditd/Wazuh/OpenDKIM/meth z trendem
  i harmonogramem okresowego testowania (domyślnie wyłączonym),
  poprawki kodu regułami (dry-run/--apply z backupem) oraz
  samonauka na doświadczeniach i indeksie BM25 (nie trening
  modelu). Docs: docs/zlom-ai-testy.md, docs/zlom-ai-audyt.md (+EN).
- `Programs/zlom-usb` — ZLOM-USB, zarządzanie urządzeniami USB,
  mount/eject/modeswitch, wykrywanie adb/fastboot/heimdall.
- `Programs/zlom-clover` — ZLOM-CLOVER 0.1.0, automat demo 5x3
  w terminalu: 25 linii, WILD/WILD x2, koniczynki +3 darmowe
  spiny, HOLD AND WIN z kulami i jackpotami demo. Wyłącznie
  wirtualne kredyty, symulacja RTP offline.
- `Programs/cx80` — CX80 0.3.0, silnik język x11: kuma wszystko,
  pisze wszystko (nazwa CX80 zostaje). 11 rdzeni języków nad
  wspólnym AST/IR (go/java/php tylko w CX80), składnia
  wymieszana w jednym programie i jednej przestrzeni nazw,
  strażnik zlom-ai (check/guard), emit do każdego języka, mapa
  składni, self-test rdzeni. Docs: docs/cx80.md,
  docs/cx80-silnik.md (+EN). Skrypty język2język Translations
  i translate zostają bez zmian.
- Automatyzacja ZLOM: `cron` zadania cykliczne, `queue` kolejki
  zadań, `notify` powiadomienia o błędach (opt-in).
- Moduły wrapper: nowe programy uruchamiane autonomicznie przez
  `zlom wrapper run <moduł>`, rejestracja/heartbeat/IPC przez
  SWAPSRV, fallback lokalny. Docs: docs/wrappers.md (+EN).
- Małe funkcje po polowaniu na błędy: `zlom doctor --fix`
  (configi/katalogi/uprawnienia/martwe sockety mux), `cola watch`
  (przebudowa przy zmianie plików), instalacja .deb/.tar z
  indeksu Termuxa w RDZA, `mouldc repl`, tłumacze ze stdin
  pipe (`echo kod | py2rust --run`, `-o -` na stdout).

- `SECURITY.md` — granice bezpieczeństwa (co chroni, a czego nie)
  i audyt wszystkich programów, raporty `docs/audit.md` w każdym programie.
- [docs/architektura.md](docs/architektura.md) — mapa programów,
  odpowiedzialność i granice modułów, komunikacja przez CLI/index/IPC.
- [DEPENDENCIES.md](DEPENDENCIES.md) — lista zależności do zainstalowania przed
  budowaniem: Termux, Debian i Windows, narzędzia opcjonalne
  per program. English: [DEPENDENCIES.en.md](DEPENDENCIES.en.md).

Stan gałęzi: `main` zawiera merge gałęzi Backend-cola (RDZA, COLA,
SWAPSRV); dalsza praca idzie na mainie. Zasada rozszerzenia: pliki
po wyjściu z rdza albo cola domyślnie dostają rozszerzenie `.rdza`
(opt-out `--keep-extension` / `RDZA_KEEP_EXTENSION=1`).

## Architektura: rdzeń Rust, auto-tłumaczenie, transport Tor/HTTPS

Zasada (Armani, 2026-12-30): **wszystkie programy mają rdzeń
w Rust, a rdzeń Rust automatycznie tłumaczy wszystkie inne języki
na Rust**. Reszta jest dodatkiem.

- Rdzeń Rust wszędzie: powłoka `Programs/zlom` (czysty Rust, własne
  FFI, zero zależności poza własnym crate'em Translations),
  menedżer pakietów `Programs/rdza` (Rust) i `Translations/`
  (Rust, zero zależności, działa offline — nie potrzebuje sieci).
- Auto-tłumaczenie na Rust przy konflikcie języka: Translations
  konwertuje Python, Kotlin, Node.js/JavaScript, C, C++ i Ruby
  na Rust automatycznie — w ZLOM-ie przy uruchamianiu pliku
  (`./skrypt.py`, `source plik.rb`, obcy shebang; interpreter
  z shebanga obecny w PATH działa natywnie), a w RDZA przy
  instalacji pakietu aplikacji (język z manifestu, rozszerzenie
  entrypointa albo jego shebang). Wyłączenie:
  `ZLOM_NO_AUTOTRANSLATE=1` / `RDZA_NO_AUTOTRANSLATE=1`.
  Pokrycie: wszystkie sześć języków w obu programach
  (rozszerzenia .py .kt/.kts .js/.mjs .c .cpp/.cc/.cxx .rb,
  shebangi python/ruby/node/kotlin/tcc).
- Transport Tor/HTTPS: RDZA pobiera indeksy i archiwa po HTTPS
  (rustls), opcjonalnie przez Tora (SOCKS5, DNS też przez Tora):
  `rdza transport-tor on|off|auto|status|test`, globalnie
  `rdza --tor|--no-tor|--tor=auto <komenda>`, config
  `transport { tor = auto socks5 = "127.0.0.1:9050" }`,
  `RDZA_TOR=1|0|auto`. Adresy .onion zawsze idą przez Tora
  (http dozwolone tylko dla .onion), a `tor_required = true`
  zamyka fallback: bez Tora błąd, nigdy clearnet. W ZLOM-ie
  builtin `tor on|off|status [host:port]` eksportuje
  `ALL_PROXY=socks5h://127.0.0.1:9050` i `RDZA_TOR=1` komendom
  potomnym (curl/wget/rdza); HTTPS bez Tora działa jak dotąd.

Kod mieszka w katalogu `Programs/zlom/`.

## Programs/rdza — menedżer pakietów RDZA

W `Programs/rdza/` mieszka RDZA 0.7.0-alpha.1, menedżer pakietów
w całości w Rust (binarka `rdza`). Korzysta automatycznie
z Translations: pakiet aplikacji w Pythonie, Kotlinie, Node.js,
C, C++ albo Ruby przy instalacji jest sam tłumaczony na Rust,
kompilowany rustc i uruchamiany jako binarka (`rdza run`),
bez interpretera. Wyłączenie: `RDZA_NO_AUTOTRANSLATE=1`.
`rdza translate [--from LANG] [--to LANG] [PLIK]` tłumaczy
dowolny plik. Builtin `rdza` w ZLOM-ie znajduje bundlowaną
binarkę `Programs/rdza/target/release/rdza`, jak nie ma jej
w PATH. Budowanie: `cd Programs/rdza && cargo build --release`
(pierwsze budowanie pobiera zależności, wymaga sieci).

RDZA 0.5.0 dokłada (moduł `Programs/rdza/src/polish.rs`): snapshoty
zestawu pakietów (`snapshot create|list|restore|delete`), `why`,
`size`, offline `bundle export|import` z manifestem SHA-256, keyring
Ed25519 (`key add <plik.pub>`, trust full/marginal), `audit
--network|--licenses`, `graph [--dot]`, `gc`, deklaratywny `apply
<profil.rdza>`, `verify` i dziennik transakcji `~/.rdza/audit.log`
(0600) pod `rdza history`. Szczegóły: `Programs/rdza/README.md`.

## Pomoc i strony man

Każdy program ma krótką pomoc `-h` / `--help` (kod wyjścia 0):
`zlom`, `rdza`, `cola`, `swapsrv`, `translate`, `mouldc` oraz
56 programów język2język (`py2rust`, `mould2py`, ...).
Strony man (sekcja 1) dla wszystkich programów są w `man/*.1`,
generowane przez `scripts/gen-man.py`. Instalacja:

```sh
scripts/install-man.sh        # ~/.local/share/man/man1 albo $PREFIX/share/man/man1 w Termuxie
man zlom
man py2rust
```

W powłoce ZLOM działa też builtin `man <program>` i `man --list`
(bez zainstalowanych stron pokazuje wbudowany opis).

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
`ZLOM_HISTSIZE`, domyślnie 1000) i jest wspólna dla paneli/sesji
mux i osobnych powłok: dopisywanie i przycinanie pod blokadą
`flock` (`~/.zlom_history.lock`), kolejne identyczne komendy
deduplikowane (też między panelami), a przed każdym promptem
powłoka dokłada wpisy z innych paneli bez restartu (`history -c`
nie jest cofane). `history`, `!!`, `!n` działają jak w bashu.

Testy:

cd Programs/zlom
cargo test

## Co działa (0.5.1)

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
  command, builtin, time, hash, trap, translate.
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
- Interaktywność: podpowiedzi z historii jak w fish (szary tekst,
  strzałka w prawo akceptuje, `ZLOM_NO_SUGGEST=1` wyłącza),
  podświetlanie składni na żywo (komenda istnieje = zielona,
  `ZLOM_NO_COLOR`/`NO_COLOR` wyłącza), motywy promptu
  `ZLOM_THEME=plain|color|minimal|atom` (atom = Atom One Dark:
  prompt, składnia, duch podpowiedzi, mux, TUI; truecolor albo
  256 kolorów, `NO_COLOR` wyłącza), prawy prompt z godziną
  i gałęzią gita (`ZLOM_NO_RPROMPT=1` wyłącza), Ctrl-R wyszukuje
  w historii przyrostowo.
- Inteligentne podpowiedzi (Unreleased, `src/suggest.rs`): Tab
  dopełnia komendy i argumenty, subkomendy i flagi znanych narzędzi
  (git, cargo, rdza, cola, swapsrv), pakiety RDZA, słowa z historii;
  duch podpowiedzi z historii albo jedynego kandydata; literówki
  rozpoznawane odległością Damerau–Levenshteina („czy chodziło
  o `git`?”). Wyłączenie `ZLOM_NO_SUGGEST=1`. Kandydaci są też
  generowani ze stron man `man/*.1` (komendy, subkomendy i
  podkomendy ze składni, flagi ze składni i sekcji OPCJE; katalogi
  jak builtin `man`: `$ZLOM_MAN_DIR`, `./man`, względem binarki,
  `~/.local/share/man/man1`, `$PREFIX/share/man/man1`, cache
  odświeżany po edycji strony) i łączone z ręcznymi tabelami,
  które zostają fallbackiem, gdy stron man nie ma.
- Multiplekser (Unreleased, `src/mux.rs`): `zlom mux new|attach|
  list|kill`, sesja = projekt/katalog, panele na PTY, detach
  i reattach bez utraty procesów, prefix Ctrl-B (`%` pionowy,
  `"` poziomy, `o` następny, `c` nowy, `x` zamknij, `d` detach).
  Limity vs tmux uczciwie w `Programs/zlom/README.md`.
- Sandbox z wyborem użytkownika: `--sandbox=full|limits|off`
  (też config/env) w ZLOM-ie i RDZA/COLA. Full = izolacja
  namespace/chroot/seccomp albo jasny błąd bez cichego obniżania;
  w Termuxie/Androidzie full zwykle niedostępne (SELinux), wtedy
  świadomy wybór limits. Patrz `SECURITY.md`.
- Język 0.3.0: tablice asocjacyjne `declare -A`, nameref
  `declare -n`, extglob `?(...) *(...) +(...) @(...) !(...)`
  w globie/case/`[[ == ]]`, `coproc`, `read -s/-p/-t`, alias
  po `&&`/`||`/`|` w tej samej linii, `BASH_REMATCH` z grupami
  przechwytującymi własnego silnika regex, `printf -v` też do
  map/elementów, builtin `rdza` (passthrough do RDZA z PATH).
- Wtyczki: `~/.zlom/plugins/*.zlom` wczytywane przy starcie
  interaktywnym w kolejności alfabetycznej, z tą samą kontrolą
  właściciela/uprawnień co `.zlomrc`; `ZLOM_NO_PLUGINS=1` wyłącza.
- Sandbox skryptów: `zlom --sandbox [--timeout N] [--clean-env]
  skrypt` — limity zasobów (CPU, pamięć, rozmiar pliku, fd),
  timeout z zabiciem grupy procesów, czyste środowisko na życzenie.
  To limity, nie izolacja namespace: ten sam użytkownik, katalog
  i sieć.
- Audyt opt-in: `ZLOM_AUDIT=1` albo `ZLOM_AUDIT=/ścieżka` zapisuje
  znacznik czasu i komendę do pliku 0600.
- Benchmarki: `cargo run --release --example bench` w
  `Programs/zlom`; testy fuzz parsera w `tests/fuzz.rs`.

- Moduły z RDZA wkompilowane w powłokę (0.4.0): format
  `.rdza`, TUI i i18n. Konfiguracja `~/.zlom/config.rdza`
  w formacie .rdza, wczytywana przy starcie REPL z kontrolą
  właściciela/uprawnień jak `.zlomrc`; zmienne środowiska mają
  pierwszeństwo przed plikiem, błędny plik = ostrzeżenie
  i start bez niego. Builtin `config` pokazuje skuteczną
  konfigurację, `config init` tworzy przykład (0600),
  `config edit` otwiera w `$EDITOR`, `config path` wypisuje ścieżkę:

shell {
    theme = "color"
    prompt = "MOJ:\\w$ "
    history_size = 2000
    suggest = true
    highlight = true
}
alias {
    ll = "ls -la"
}
env {
    EDITOR = "nano"
}
plugins {
    enabled = true
}

- i18n: komunikaty powłoki po polsku albo angielsku,
  `ZLOM_LANG=pl|en`, potem `LANG`, domyślnie polski (inaczej niż
  w RDZA, gdzie domyślny był angielski). Pokrycie: błędy komend,
  strażnik, powiadomienia o zadaniach, nagłówek help, opcje CLI,
  config/TUI; opisy builtinów w `help` zostają po polsku.
- `tui`: pełnoekranowy przeglądacz z RDZA (bez crossterma, ANSI
  + własne FFI): zakładki Historia / Pliki / Zadania (Tab, 1/2/3),
  `/` szuka w historii, Enter wykonuje komendę albo robi cd
  na katalogu, `q`/Esc wychodzi. Wymaga terminala.

Przykłady:

echo witaj $USER | tr a-z A-Z
for i in 1 2 3; do echo $i; done
x=$(echo podstawienie); echo $((6*7))
sleep 5 & jobs; fg
translate --run program.py

## Translations 0.4.0 — wspólny IR

Translator to podzbiór języków, nie pełna kompatybilność. IR 0.3.0:
listy, słowniki, indeksowanie, for-each, metody znane IR, funkcje
matematyczne, podstawowe try/except/throw; analiza typów (element
listy, klucz/wartość słownika, promocja int+float, typy zwracane);
błędy z linią, kolumną i nazwą konstrukcji; testy zgodności wyników
wykonywania (`tests/conformance.rs`) i macierz kompatybilności
w `Translations/README.md`. 56 programów język2język działa dalej.

## Auto-tłumaczenie przy konflikcie języka

Komendy język2język (`py2rust`, `rust2py`, ... — 56 programów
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

Audyt bezpieczeństwa wszystkich programów (2026-12-30): raport
`SECURITY.md` PL+EN i `docs/audit.md` w każdym programie. SWAPSRV:
constant-time token, limity połączeń/body, traversal i symlinki,
podpis HMAC weryfikowany. ZLOM: obejścia guarda, trust wtyczek
i configów. RDZA/COLA: traversal pakietów, bezpieczna ekstrakcja
archiwów, zgoda na skrypty maintainerów osobna od `RDZA_YES`.
Translations: limity zagnieżdżenia, escapowanie interpolacji.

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

## Uczciwe limity

- Regex `[[ =~ ]]`: własny silnik podzbioru, semantyka POSIX
  (najdłuższe dopasowanie), bez backreferencji i lookaheadów;
  patologiczne wzorce mają limit kroków.
- `trap` obsługuje wszystkie łapalne sygnały oraz EXIT i ERR
  (`trap '' SYGNAŁ` ignoruje, `trap - SYGNAŁ` zdejmuje, `trap -p`
  listuje); w podpowłoce trapy resetują się jak w bashu, ignorowane
  zostają ignorowane. Alias przesłaniający istniejącą komendę
  zdefiniowany wewnątrz konstrukcji złożonej nie zadziała tam.
- Błędy składni wskazują linię i kolumnę (`linia 3, kolumna 10: ...`),
  też w skryptach wielolinijkowych. Przekierowania: `exec {fd}>plik`
  (przydział wolnego fd >= 10 do zmiennej), `read -u N`, `<&N`/`>&N`
  z walidacją fd, `PIPESTATUS`, `$BASHPID`.
- Coproc: jeden o danej nazwie, fd CLOEXEC (numer fd przekazany
  jako argument do programu zewnętrznego nie odziedziczy fd).
- Sandbox to limity zasobów i timeout, nie izolacja: brak
  namespace, ten sam użytkownik/katalog/sieć. RLIMIT_AS może być
  odrzucany na części Androidów — reszta limitów dalej działa.
- Edytor: linia dłuższa niż terminal może rozjechać kursor;
  podświetlanie jest leksykalne, nie pełnym parsowaniem.
- `translate` obsługuje podzbiór języków; `--run` wymaga rustc.
- Nietestowane na prawdziwym Termuxie/Androidzie w tej wersji.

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
- `Programs/zlom/src/prompt.rs` — motywy promptu i prawy prompt.
- `Programs/zlom/src/plugins.rs` — wtyczki ~/.zlom/plugins.
- `Programs/zlom/src/sandbox.rs` — limity zasobów i timeout.
- `Programs/zlom/src/audit.rs` — dziennik audytu opt-in.
- `Programs/zlom/src/regex.rs` — silnik regex dla [[ =~ ]].
- `Programs/zlom/src/format/` — format .rdza z RDZA.
- `Programs/zlom/src/config.rs` — ~/.zlom/config.rdza, builtin config.
- `Programs/zlom/src/i18n.rs` — komunikaty PL/EN z RDZA.
- `Programs/zlom/src/tui.rs` — przeglądacz TUI z RDZA.
- `Programs/zlom/tests/integration.rs` — testy end-to-end binarki.
- `Programs/zlom/tests/fuzz.rs` — testy fuzz parsera i sandboxa.
- `Programs/zlom/examples/bench.rs` — benchmarki startu i wykonania.
- `Translations/` — tłumacze kodu (biblioteka + CLI `translate`).

## Licencja

MIT, patrz `LICENSE`.

## COLA — jeden backend, zwykły program

Backend budowania nazywa się COLA (działa jak dawna OdRdza, ale to
jeden backend o nazwie cola; legacy deskryptor `OdRdza.rdza` jest
czytany tylko jako zgodność konfiguracji). Deskryptor: `Cola.rdza`.

    cola build|test|install|clean|deps|configure|check|package|rebuild [--dir KATALOG]
    cola build
    cola apk build|check|install|run   # APK przez cargo-apk, przykład examples/cola-apk
    cola build --apk                   # skrót APK
    cola chimera                   # Chimera CI: pipeline z bloku chimera w Cola.rdza
    cola maltego export [-o PLIK]  # encje i transformy Maltego grafu pakietów

COLA stoi w miejscu cargo i make: komendy cargo (build --release,
check, test, run, add, remove, update, search, publish --yes, init,
new, fmt, clippy, doc, bench, tree, metadata, login/logout, help
<KOMENDA>) deleguje do prawdziwego cargo z tymi samymi argumentami
i kodem wyjścia; komendy make (cola bez argumentów = cel domyślny,
cola <CEL>, -j N, -C KATALOG, -f PLIK, VAR=wartość) obsługuje przez
make albo deskryptor Cola.rdza. Priorytet: flagi cargo idą do cargo,
bez flag Cola.rdza wygrywa z Cargo.toml, a Cargo.toml z Makefile.
Postawienie w miejscu cargo: alias cargo=cola albo wrapper
Programs/rdza/scripts/cargo w PATH (cola --install-alias). COLA nie
reimplementuje wnętrzności cargo/rustc — deleguje do nich.

Program `cola`: binarka Rust `src/bin/cola.rs` (cargo build --release
daje target/release/cola) albo wrapper `scripts/cola` do ~/.local/bin.
Obcy entrypoint (main.py, main.rb, ...) tłumaczy się automatycznie
na Rust przed buildem. Rdzeń Rust, transport Tor/HTTPS jak w RDZA.

## SWAPSRV — serwer modułów

W `Programs/swapsrv/` mieszka SWAPSRV 0.2.0, dwukierunkowy serwer
modułów/bibliotek w Rust (deskryptor `Programs/SWAPSRV.arm21`).
Drugi program pobiera moduł albo publikuje własny przez port
127.0.0.1:7421: `swapsrv list|info|get|put`, publikacja z tokenem
i zgodą w configu, weryfikacja SHA-256, brak cichego nadpisywania
(409/--force), audit log. Builtin `swapsrv` w ZLOM-ie, rejestr
dla RDZA (`rdza repo add swapsrv http://127.0.0.1:7421`), akcje
publish/fetch dla COLA, `swapsrv get --translate` tłumaczy obcy
moduł na Rust. Pliki po wyjściu z rdza albo cola domyślnie dostają
rozszerzenie `.rdza` (opt-out `--keep-extension` /
`RDZA_KEEP_EXTENSION=1`). Szczegóły: `Programs/swapsrv/README.md`.

Autostart i index: serwer uruchamia się sam przy starcie
programów ekosystemu (health 127.0.0.1:7421, daemon pod lockiem,
wyłączenie `SWAPSRV_AUTOSTART=0`/`swapsrv autostart off`) i
wystawia index programów/modułów do współdzielenia
(`swapsrv index`, `GET /index`, `cx80 index`,
`zlom wrapper discover`). Docs: docs/zlom-ai-audyt.md (+EN).

Audyt własnego serwera: `swapsrv nikto [URL]` (nagłówki, metody,
ujawnianie wersji, niebezpieczne ścieżki i traversal, upload bez
tokenu, TLS, rekomendacje) oraz `swapsrv burp` (proxy-audyt
własnego ruchu, tokeny redagowane w logu). Cel spoza localhost
wymaga `--i-own-this-server` i zgody w configu. Lista modułów
wymaga tokenu. Szczegóły: `Programs/swapsrv/README.md`,
`Programs/swapsrv/docs/audit.md`.

## Obsługiwane platformy

| Platforma | Aliasy | Triple Rusta | Stan |
|---|---|---|---|
| android-arm | android arm | armv7-linux-androideabi | deklarowana |
| android-arm64 | android aarch64 | aarch64-linux-android | deklarowana |
| termux-arm | android termux (arm) | armv7-linux-androideabi | deklarowana |
| termux-aarch64 | android termux | aarch64-linux-android | testowana (telefon Armaniego, Moto G54) |
| linux-x86_64 | Linux amd64 | x86_64-unknown-linux-gnu | testowana |
| linux-aarch64 | Linux arm64 | aarch64-unknown-linux-gnu | przygotowana (skrypt release ARM64, cross/natywnie) |
| linux-i386 | i686 | i686-unknown-linux-gnu | deklarowana |
| windows-x86_64 | win64 | x86_64-pc-windows-gnu | przygotowana (compile-only, ZLOM) |
| macos-aarch64 | macos-arm64 | aarch64-apple-darwin | przygotowana (compile-only, ZLOM) |
| macos-x86_64 | darwin | x86_64-apple-darwin | przygotowana (compile-only, ZLOM) |

Wspólny moduł: `Programs/common/platform.rs`, kopia w każdym
programie. `zlom --platform` pokazuje wykrytą platformę,
`cola build --target android-arm64` mapuje nazwę na triple,
pakiet RDZA deklaruje `platforms = [...]` w `rdza.rdza`,
moduł SWAPSRV pole `platform` w `module.rdza`.

Assety release ARM64 (`zlom-<wersja>-termux-aarch64.tar.gz`
budowany natywnie na telefonie i
`zlom-<wersja>-linux-aarch64.tar.gz` cross z x86_64 albo
natywnie, z sumami SHA256 i install.sh):
`scripts/build-arm64-release.sh`, opis w
[docs/arm64-release.md](docs/arm64-release.md).


## Dwa rdzenie: Rust i MOULD

Każda aplikacja ma rdzeń Rust i obok niego rdzeń MOULD
(`src/mould_core.rs`): osadzony parser/kompilator MOULD, kształty
`mould`, capability, uruchamianie `.mould`. Punkty integracji:
ZLOM builtin `mould check|info|emit|run`, RDZA/COLA komenda
`rdza mould ...` i pakiety `language = "mould"`, SWAPSRV komenda
`swapsrv mould ...` (walidacja modułów .mould przed publikacją),
Translations frontend/backend MOULD i 14 programów język2język
z MOULD (razem 56).
