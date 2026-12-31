# ZLOM-PROC — menedżer procesów

Menedżer procesów ekosystemu ZLOM: lista procesów z `/proc`, widok
drzewa, jednorazowy snapshot w stylu top (też `--json`), start/stop/kill,
priorytety nice/renice własnych procesów oraz kontrola usług
użytkownika przez `systemctl --user` z wykrywaniem menedżera usług
i trybem `--dry-run`. Rdzeń Rust i rdzeń MOULD obok siebie (zależności
tylko własne crate'y repo: `../mould` i `../../Translations`).

## Uruchomienie

    cd Programs/zlom-proc && cargo build --release
    ./target/release/zlom-proc list
    ./target/release/zlom-proc top --json --limit 10

## Lista, drzewo, top

    zlom-proc [list] [--user] [--sort pid|cpu|mem|name] [--limit N] [--json]
    zlom-proc tree [--pid PID] [--user] [--json]
    zlom-proc top [--sort cpu|mem|pid|name] [--limit N] [--json]
    zlom-proc show <pid> [--json]

Dane pochodzą z `/proc/<pid>/stat|status|cmdline`, `/proc/meminfo`,
`/proc/loadavg` i `/proc/uptime` (`--proc KATALOG` czyta procfs
z innego miejsca, np. fixture'ów testowych). `--user` pokazuje tylko
własne procesy, `--limit 0` wyłącza limit. `top` to snapshot, nie
interaktywny ekran; `%CPU` jest średnią od startu procesu (jednorazowy
odczyt nie zna chwilowego zużycia), `%MEM` to RSS względem RAM.

## Start, stop, kill

    zlom-proc start [--nice N] [--wait] [--log PLIK] [--dry-run] -- <polecenie> [args...]
    zlom-proc nice <N> [--wait] [--log PLIK] -- <polecenie> [args...]
    zlom-proc stop [--timeout SEK] [--force] [--yes] [--dry-run] <pid>...
    zlom-proc kill [-s SYGNAŁ|-SYGNAŁ] [--yes] [--dry-run] <pid>...

`start` domyślnie uruchamia w tle w nowej sesji (wyjście do `/dev/null`
albo `--log PLIK`, dopisywane) i wypisuje pid; `--wait` czeka na koniec
i zwraca kod wyjścia dziecka (128+sygnał, gdy zabite sygnałem).
`stop` wysyła SIGTERM i czeka domyślnie 5 s, `--force` po czasie dobija
SIGKILL (cel sprawdzany ponownie przed dobiciem, na wypadek przejęcia
pid). `kill` bez `-s` wysyła SIGTERM; sygnał można podać nazwą
(`TERM`, `SIGKILL`, `usr1`) albo numerem (`-9`).

Zasady bezpieczeństwa, bez wyjątków:

- nigdy pid 1 ani pid <= 0 (init i grupy procesów),
- nigdy własny proces zlom-proc,
- cudzy proces tylko po potwierdzeniu: interaktywnie `[t/N]`
  albo flagą `--yes` (bez terminala i bez `--yes` jest odmowa),
- `--dry-run` pokazuje, co by się wysłało/uruchomiło, i nic nie robi.

## Priorytety

    zlom-proc renice <pid> <nice> [--dry-run]
    zlom-proc start --nice 10 -- <polecenie>

Nice w zakresie -20..19, renice tylko własnych procesów (root może
cudze; pid 1 nigdy). Przy starcie nice ustawia się w dziecku przed
exec (`setpriority`), więc nie ma wyścigu z już działającym procesem.
Obniżenie nice poniżej bieżącego (wyższy priorytet) zwykle wymaga
roota — błąd jest raportowany wprost, bez cichego przycinania.

## Usługi

    zlom-proc service list|status|start|stop|restart|enable|disable|is-active [nazwa]
                       [--user|--system] [--yes] [--dry-run]
    zlom-proc service detect

Domyślny zakres to usługi użytkownika: `systemctl --user <akcja> <nazwa>`.
Wykrywanie: systemd tylko, gdy działa jako PID 1 (`/run/systemd/system`)
i jest `systemctl`; sam binarny systemctl bez działającego systemd
(kontener, Termux) nie wystarczy. Bez systemd zostaje SysV
(`service <nazwa> <akcja>`), który nie ma usług użytkownika — zakres
użytkownika jest wtedy błędem, nie cichym przejściem na systemowy,
a `enable`/`disable`/`is-active` nie mają odpowiednika. Gdy nie ma
żadnego menedżera usług (Android/Termux), program mówi to wprost
i odsyła do `start`/`stop`. Akcje zmieniające usługę systemową
(`--system`) wymagają potwierdzenia albo `--yes`. `--dry-run` wypisuje
dokładne polecenie i nic nie wykonuje. Kod wyjścia usługi jest
przekazywany dalej (np. `status` nieaktywnej usługi daje 3).

## Rdzeń MOULD

Obok rdzenia Rust działa rdzeń MOULD (wzorzec `mould_core` ze SWAPSRV):
wbudowane źródło z kształtami `Proces` i `Usluga` oraz obsługa
programów użytkownika:

    zlom-proc mould check <plik.mould>
    zlom-proc mould info <plik.mould>
    zlom-proc mould emit <plik.mould>   # źródło Rusta na stdout
    zlom-proc mould run <plik.mould>    # kompilacja rustc + wykonanie

`run` kompiluje do Rusta i wykonuje z limitem czasu (10 s) i wyjścia
(1 MiB na strumień) w prywatnym katalogu tymczasowym 0700; capability
deklarowane w źródle MOULD obowiązują jak w `mouldc`. Przykład:
`examples/proces.mould`.

## Pomoc, wersja, kody wyjścia

`-h`/`--help`, `-V`/`--version`, strona man: `man/zlom-proc.1`.
Kody wyjścia: 0 sukces, 1 błąd, 2 błąd użycia.

## Limity

Linux/Android (Termux) z procfs; na innych systemach kompiluje się,
ale lista procesów i sygnały nie zadziałają. Brak interaktywnego top,
brak cgroup/systemd-scope, brak wysyłania sygnałów do grup procesów
(świadomie). Testy: `cargo test` (parsowanie fixture'ów /proc, budowa
drzewa, zasady bezpieczeństwa, wykrywanie usług, rdzeń MOULD, smoke CLI).
