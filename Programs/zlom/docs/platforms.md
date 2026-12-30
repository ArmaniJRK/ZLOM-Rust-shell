# ZLOM — platformy (macierz)

Stan uczciwie: **testowana** = działa i jest używana na sprzęcie;
**deklarowana** = nazwa/triple w `platform.rs`, bez testu na
sprzęcie; **przygotowana** = kod kompiluje się na target
(`cargo check`), funkcje POSIX degradują się do jasnego błędu,
ale nikt jeszcze nie uruchamiał tego na docelowym systemie.

| Platforma | Aliasy | Triple Rusta | Stan |
|---|---|---|---|
| linux-x86_64 | Linux amd64 | x86_64-unknown-linux-gnu | testowana |
| termux-aarch64 | android termux | aarch64-linux-android | testowana (Moto G54 Armaniego) |
| android-arm64 | android aarch64 | aarch64-linux-android | deklarowana |
| android-arm | android arm | armv7-linux-androideabi | deklarowana |
| termux-arm | android termux (arm) | armv7-linux-androideabi | deklarowana |
| linux-i386 | i686 | i686-unknown-linux-gnu | deklarowana |
| windows-x86_64 | win64, windows | x86_64-pc-windows-gnu | przygotowana (compile-only) |
| macos-aarch64 | macos-arm64, darwin-arm64 | aarch64-apple-darwin | przygotowana (compile-only) |
| macos-x86_64 | macos-amd64, darwin, osx | x86_64-apple-darwin | przygotowana (compile-only) |

`zlom --platform` pokazuje wykrytą platformę, możliwości
(job-control/sygnały/raw-terminal/mux/sandbox) oraz katalogi
home i zlom.

## Warstwa abstrakcji (`src/os.rs`)

Jedno miejsce odpowiada na: katalog domowy (`$HOME` unix/Termux,
`%USERPROFILE%` Windows), katalog ZLOM-a (`~/.zlom` unix/macOS/
Termux — celowo ten sam układ; `%APPDATA%\zlom` Windows;
`ZLOM_HOME` nadpisuje wszędzie), separator ścieżek i listy PATH
(`:` unix, `;` Windows), sufiks exe (`.exe`) i biblioteki
(`.so`/`.dylib`/`.dll`), PATHEXT, zmienne HOME/USER vs
USERPROFILE/USERNAME oraz flagi możliwości platformy.
Czyste funkcje biorą getter środowiska, więc reguły Windows/macOS
są testowane jednostkowo także na Linuksie.

## Co działa gdzie

- **Linux / Termux**: wszystko — job control (Ctrl-C/Ctrl-Z,
  jobs/bg/fg), sygnały, edytor raw, TUI, mux (PTY), sandbox
  `limits`, a `full` tylko Linux x86_64/aarch64 (w Termuxie
  jasny błąd, bez cichego obniżenia).
- **macOS (przygotowane)**: unix, więc job control, sygnały
  (numery BSD: CHLD=20, CONT=19, STOP=17, TSTP=18), termios
  (tcflag_t = unsigned long, c_cc od 32, VMIN=16/VTIME=17),
  errno przez `__error`, RLIMIT_* i TIOCGWINSZ mają osobne
  stałe. Mux niedostępny (PTY przez linuxowe ioctle
  TIOCGPTN/TIOCSPTLCK) — jasny błąd. Sandbox `full`
  niedostępny (namespaces to Linux), `limits` przez setrlimit.
  Niesprawdzone na sprzęcie: zachowanie termios/job control.
- **Windows (przygotowane)**: REPL, `-c`, skrypty, wbudowane
  komendy, zewnętrzne komendy z PATH+PATHEXT, zadania w tle
  (`&`, `jobs`, `fg`, `wait` — uchwyty dzieci trzyma rejestr
  w `sys.rs`, czekanie przez WinAPI), `kill` tylko TERM/KILL
  (TerminateProcess) i `kill -l`. Niedostępne z jasnym błędem:
  job control/`bg`/Ctrl-Z, sygnały POSIX poza TERM/KILL, mux,
  TUI, sandbox `limits` i `full` (jawne `--sandbox=off` działa),
  host.fs pluginów (brak O_NOFOLLOW). Edytor degraduje się do
  czytania linii z promptem (bez raw mode). HOME uzupełniane
  z USERPROFILE, config w `%APPDATA%\zlom`.

## Sprawdzanie cross-compile

    rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin x86_64-apple-darwin
    cargo check --target x86_64-pc-windows-gnu
    cargo check --target aarch64-apple-darwin
    cargo check --target x86_64-apple-darwin

To samo robi macierz `testy-platformy` w `.gitlab-ci.yml`
(workflow celowo wyłączony `when: never` — brak minut GitLaba).
Windows natywnie może też używać `x86_64-pc-windows-msvc`;
deklarowany triple to gnu, bo da się go sprawdzić z Linuksa.

## Kopie `platform.rs`

Kanoniczna: `Programs/common/platform.rs`; identyczna kopia
w `Programs/zlom/src/platform.rs`. Pozostałe kopie
(`Programs/rdza/src/platform.rs`, `Programs/swapsrv/src/platform.rs`,
`Translations/src/platform.rs`) wymagają tej samej aktualizacji
przy najbliższej zmianie tych programów — do tego czasu ich
`Platform::parse` nie zna windows/macos.
