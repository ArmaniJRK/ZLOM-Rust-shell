# ZLOM — powłoka w Rust

ZLOM 0.6.0-alpha.2 to powłoka w stylu bash/sh w całości w Rust, zero
zależności zewnętrznych poza własnym crate'em `Translations`
z tego repozytorium. Sygnały, grupy procesów i termios idą przez
własne FFI, buduje się offline (Linux, Termux).

Powłoka logowania: `zlom -l` / `zlom --login` (tak Termux
uruchamia domyślną powłokę sesji po `chsh`) oraz argv0 `-zlom`
wczytują `~/.zlom_profile`, potem `~/.zlomrc` i wtyczki
(te same zasady zaufania: tylko własny plik bez zapisu dla
grupy/innych). `-i`/`--interactive` wymusza tryb interaktywny,
kombinacje `-li`/`-lic "komenda"` działają jak w bash/sh,
`zlom -c "komenda" [nazwa [argumenty]]` ustawia `$0`/`$1...`,
`--` kończy opcje, argument pozycyjny to skrypt. Ustawienie
w Termuxie: zbuduj, skopiuj binarkę do `$PREFIX/bin/zlom`,
sprawdź `zlom -l -c 'echo dziala'`, potem `chsh` i wybierz
`zlom`. Odzyskiwanie: sesja failsafe w Termuxie albo usunięcie
`~/.termux/shell` przywraca domyślny bash.

Funkcje: job control (Ctrl-C/Ctrl-Z, jobs/bg/fg), edytor linii
z podpowiedziami z historii i podświetlaniem składni, motywy promptu (plain/color/minimal/atom), Ctrl-R, funkcje, pętle, if/case, tablice i tablice
asocjacyjne, coproc, extglob, podstawianie komend i arytmetyka,
heredoki, wtyczki `~/.zlom/plugins`, config `~/.zlom/config.rdza`
w formacie .rdza, TUI (`tui`: historia/pliki/zadania), i18n PL/EN,
sandbox dla skryptów, audyt komend, strażnik destrukcyjnych komend.

Auto-tłumaczenie: plik obcego języka (`./skrypt.py`, `.rb`, `.js`,
`.kt`, `.c`, `.cpp`, obcy shebang) tłumaczy się automatycznie
na Rust przez Translations i uruchamia. Wyłączenie:
`ZLOM_NO_AUTOTRANSLATE=1`.

Transport: builtin `tor on|off|status` ustawia proxy SOCKS5
komendom potomnym. Builtiny `rdza`, `cola` i `swapsrv` znajdują
bundlowane programy z `Programs/`.

Inteligentne podpowiedzi: Tab dopełnia komendy, argumenty,
subkomendy i flagi znanych narzędzi (git, cargo, rdza, cola,
swapsrv, builtiny), pakiety RDZA i słowa z historii; duch
podpowiedzi bierze historię, a gdy jej brak, jedynego kandydata
z tabel. Literówka komendy dostaje propozycję poprawki
(„czy chodziło o `git`?”). Wyłączenie: `ZLOM_NO_SUGGEST=1`
albo `suggest = false` w configu. Kandydaci są też generowani
ze stron man `man/*.1` (komendy, subkomendy/podkomendy ze
składni, flagi ze składni i OPCJI; katalogi jak builtin `man`:
`$ZLOM_MAN_DIR`, `./man`, względem binarki,
`~/.local/share/man/man1`, `$PREFIX/share/man/man1`; cache
odświeżany po edycji strony, pliki `.1.gz` pomijane) i łączone
z ręcznymi tabelami, które zostają fallbackiem bez stron man.

Historia `~/.zlom_history` (0600, limit `ZLOM_HISTSIZE`) jest
wspólna dla paneli/sesji mux i osobnych powłok: zapis i
przycinanie pod blokadą `flock` na `~/.zlom_history.lock`,
dedup kolejnych identycznych komend (też między panelami),
synchronizacja przed promptem dokłada wpisy z innych paneli
bez restartu i nie cofa `history -c`.

Mysz i dotyk: raporty SGR 1006 (tryby 1000/1002/1006); w Termuxie
stuknięcie = klik, przeciągnięcie palcem = drag, szybkie
przesunięcie = swipe, pinch-zoom obsługuje sam Termux (rozmiar
czcionki) i nie wysyła go do aplikacji. Edytor linii: klik stawia
kursor (też w zawiniętej linii), przeciągnięcie zaznacza tekst
i kopiuje go OSC 52 do schowka, 2x klik/długie przytrzymanie
zaznacza słowo, kółko i swipe góra/dół chodzą po historii,
swipe lewo/prawo = ruch o słowo, prawy klik przyjmuje podpowiedź.
TUI: klikalne zakładki i wiersze (2x klik = Enter), kółko,
swipe zmienia widok/stronę, prawy klik = Esc. Wyłączenie
`ZLOM_MOUSE=0` przywraca zaznaczanie terminala (w Termuxie też
długie przytrzymanie).

Motyw Atom: `ZLOM_THEME=atom` albo `theme = "atom"` w configu
włącza kolorowy interfejs w stylu Atom One Dark — prompt
(fiolet/niebieski/zielony, status czerwony), podświetlanie
składni (komenda niebieska, słowo kluczowe fioletowe, napis
zielony, zmienna czerwona, liczba pomarańczowa, komentarz szary
kursywą), duch podpowiedzi, pasek statusu mux i zakładki TUI.
Truecolor przy `COLORTERM=truecolor`, inaczej przybliżenie do
256 kolorów; `NO_COLOR`/`ZLOM_NO_COLOR` wyłącza kolory.

Multiplekser: `zlom mux new <nazwa> [katalog] [-d] [--restore]`,
`mux attach <nazwa> [--guest] [--token T]`, `mux list`,
`mux windows|clients <nazwa>`, `mux share <nazwa> [--rw]`,
`mux unshare`, `mux save-layout|layout <nazwa>`, `mux clipboard`,
`mux new-window <nazwa>`, `mux kill` — wiele niezależnych sesji
projektów, wielu klientów na jedną sesję, daemon przeżywa
zamknięcie aplikacji, układ paneli autosave i restore.
Udostępnianie innemu użytkownikowi tokenem: gość read-only,
właściciel po UID socketa. Okna i panele na PTY, kolory SGR
per komórka, scrollback (1000 linii, `ZLOM_MUX_SCROLLBACK`),
tryb kopiowania Ctrl-B [ (k/j/h/l, v zaznacz, y kopiuj OSC 52,
PgUp/PgDn, g/G, q), wklejanie Ctrl-B ], mysz i dotyk SGR 1006 (klik fokus,
kółko scroll, przeciąganie zaznacza, przeciąganie granicy
zmienia rozmiar panelu, klik okna na pasku statusu, 2x klik
panelu = zoom, swipe pionowy przewija stronę), ekran alternatywny dla
programów pełnoekranowych, znaki szerokie Unicode. Prefix
Ctrl-B: %/" podział, o następny panel, x zamknij, c nowe okno,
n/p, 0-9, , nazwa, & zamknij okno, </> przesuń okno, d detach.
Limity: znaki łączące pomijane, restore nie odtwarza procesów
ani scrollbacku, rozmiar pod najmniejszego klienta właściciela.

Pluginy API 2.0: `plugin list|search|install|enable|disable|info|run`,
rejestr przez SWAPSRV: `plugin search [zapytanie]` listuje paczki
`plugin-<nazwa>` (kind rdza-package), `plugin install <nazwa>[@wersja]`
pobiera bundle (manifest + pliki base64) i instaluje z tą samą
walidacją co lokalnie (native_trust z rejestru zawsze zerowane),
`plugin publish <nazwa>` publikuje bundle; `--native-so` publikuje
samo .so, `plugin fetch` pobiera samo .so,
manifest `plugin.rdza`, dynamiczne ładowanie bez restartu, pluginy
Python (shim `zlom_plugin`), Rust/proces (JSON-RPC po stdio) i native
.so (dlopen, jawne zaufanie `--trust-native`, bez izolacji).
Uprawnienia w manifeście: fs_read/fs_write, network, exec, env;
izolacja per plugin `sandbox = "full|limits|off"` (full = bubblewrap
albo jasny błąd). Szczegóły: [docs/plugins.md](docs/plugins.md),
przykłady w `examples/plugins/`.

Platformy: testowane Linux x86_64 i Termux aarch64 (Moto G54);
deklarowane android-arm/arm64, termux-arm, linux-i386;
przygotowane (compile-only, `cargo check
--target x86_64-pc-windows-gnu`; bez testu na sprzęcie Windows)
Windows x86_64 i macOS aarch64/x86_64. Na Windows mux (brak
ConPTY+named pipes), TUI (brak Console/VT raw mode) i sandbox
`limits`/`full` (brak Job Objects/AppContainer) kończą się
jasnym błędem 126 — nigdy cichym obniżeniem; jawne
`--sandbox=off` działa. REPL/`-c`/skrypty/komendy PATH+PATHEXT
są zamierzone jako działające.
Warstwa abstrakcji: `src/os.rs`; macierz i szczegóły:
[docs/platforms.md](docs/platforms.md). `zlom --platform`
pokazuje platformę i możliwości.

Budowanie i testy:

    cargo test
    cargo build --release
    ./target/release/zlom

Szczegóły i limity: root README repozytorium. English:
[README.en.md](README.en.md).

Bezpieczeństwo: piaskownica skryptów ma trzy tryby do wyboru
użytkownika — `zlom --sandbox=full|limits|off skrypt` (domyślny
też w configu: `sandbox { mode = "limits" }`, pierwszeństwo
CLI > `ZLOM_SANDBOX_MODE` > config). `full` = namespaces
(user/mount/pid/net) + chroot + seccomp, tylko Linux
x86_64/aarch64, widoczny tylko plik skryptu, brak sieci;
niedostępne `full` (np. Termux/Android) to jasny błąd i skrypt
nie startuje — nigdy ciche obniżenie do `limits`. `limits` =
timeout, limity zasobów i opcjonalny czysty env, bez izolacji
plików/sieci. `off` = jawny brak piaskownicy. Strażnik
destrukcyjnych komend jest pasem bezpieczeństwa, nie sandboxem:
programy uruchamiane z powłoki działają z uprawnieniami
użytkownika i powłoka ich nie izoluje. Tabela granic:
[../../SECURITY.md](../../SECURITY.md). Szczegóły: [docs/audit.md](docs/audit.md).

Narzędzia:

- ZLOM Doctor: `doctor [--json] [--fix]` — diagnostyka całego
  środowiska RDZA: obecność i wersje rdza/cola/swapsrv/translate,
  configi, platforma, tor, PATH, uprawnienia, dysk, podpowiedzi
  naprawy; `--fix` tworzy katalogi robocze i poprawia chmod
  configów. Też `zlom doctor`.
- ZLOM Watch: `watch <ścieżka...> --exec KOMENDA [-r]
  [--debounce MS] [--polling]` — monitorowanie plików i zdarzeń
  (inotify, fallback polling), komenda po zmianie dostaje
  $ZLOM_WATCH_PATH. Też `zlom watch`.
- ZLOM Session: `session list|save|restore|show|delete|mux
  <nazwa>` — sesje terminala: cwd, env (bez sekretów), aliasy
  i historia w `~/.zlom/sessions/<nazwa>.rdza`, integracja
  z multiplekserem mux. Też `zlom session`.
- ZLOM Backup: `backup create [nazwa] [--keep N]|list|show|verify|
  restore <nazwa> [--force]|delete <nazwa>` — snapshoty sesji
  i konfiguracji (`~/.zlomrc`, `~/.zlom/config.rdza`,
  `~/.zlom/sessions/*.rdza`, `~/.zlom/plugins/`) w
  `~/.zlom/backups/<nazwa>/` z manifestem SHA-256; restore najpierw
  weryfikuje sumy, bez `--force` nie nadpisuje różniących się plików.
  Poza zakresem: historia, audit logi, sockety mux, configi innych
  programów. Snapshot nie jest szyfrowany (0700/0600). Też `zlom backup`.
- ZLOM Sysmon: `sysmon [--json] [--top] [--cpu-max PCT]
  [--mem-max PCT] [--disk-max PCT]` — monitoring systemu z /proc:
  CPU, RAM, dysk, sieć, procesy; przekroczenie progu daje ALERT
  i status 2. Też `zlom sysmon`.
- Automatyzacja (`cron`/`queue`/`notify`, też `zlom cron|queue|notify`):
  zadania cykliczne `cron add --every 5m|--schedule "0 9 * * mon-fri"`
  (5 pól jak crontab: listy/zakresy/kroki, nazwy dni i miesięcy,
  aliasy `@daily` itd.; czas lokalny, pominięte uruchomienia łączą
  się w jedno) z komendą po `--` albo własnym `--script PLIK`,
  `cron list|show|run|enable|disable|remove`, `cron run-due`
  i daemon `cron daemon [--detach|--stop]` (log `~/.zlom/cron.log`).
  Kolejka `queue add [--priority N] [--retries N] [--retry-delay S]
  [--delay S] -- KOMENDA`, `queue list|show|cancel|retry|remove|clear`,
  sekwencyjne `queue run [--once|--max N]` i `queue worker
  [--detach|--stop]`; statusy pending/running/done/failed/cancelled.
  Stan w `~/.zlom/cron.rdza` i `~/.zlom/queue.rdza` (format .rdza,
  0600 w katalogu 0700, symlinki odrzucane, cudze/zapisywalne dla
  innych pliki i skrypty odrzucane). Zadania działają bez stdin,
  z oczyszczonym PATH i strażnikiem ścisłym (`--unsafe` wyłącza),
  opcjonalnie `--timeout S` (status 124) i `--sandbox limits`
  (dla `--script` też `full`; niedostępne = jasny błąd, bez
  cichego obniżenia). Samo dodanie zadania niczego nie uruchamia
  w tle — daemon/worker to opt-in.
- Powiadomienia o błędach: `notify on|off|status|send|test|log`,
  `notify run -- KOMENDA` i `watch --notify-on-error`. Domyślnie
  wyłączone (opt-in; `ZLOM_NOTIFY=1/0` nadpisuje). Błąd zadania
  cron/kolejki daje wpis w `~/.zlom/notifications.log` (0600),
  dzwonek terminala i powiadomienie pulpitu przez zaufany
  `notify-send` albo `termux-notification`, gdy dostępny;
  `--no-notify` przy zadaniu wyłącza je dla tego zadania.
