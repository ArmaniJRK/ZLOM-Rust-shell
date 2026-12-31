# ZLOM-DEV — centrum deweloperskie

Jeden program do codziennej pracy nad projektem w ekosystemie
ZLOM: git, budowanie Rusta przez COLA (albo cargo), RDZA,
diagnostyka projektu i rdzeń MOULD obok rdzenia Rust
(wzorzec `mould_core` z SWAPSRV, zależności `../mould`
i `../../Translations`).

## Uruchomienie

    cd Programs/zlom-dev && cargo build --release
    ./target/release/zlom-dev --help
    ./target/release/zlom-dev doctor

Projekt wykrywany jest od bieżącego katalogu w górę po
`Cola.rdza` / `Cargo.rdza` / `Cargo.toml` (legacy `OdRdza.rdza`);
`--dir KATALOG` (albo `-C`) wskazuje inny katalog startowy.

## Komendy

Projekt:

    zlom-dev info              wykryty projekt: root, rodzaj, manifesty
    zlom-dev doctor            diagnostyka: manifesty, układ, git, narzędzia

Git — bezpieczne wrappery, destrukcyjne komendy
(reset/clean/checkout/restore/rebase/merge/stash/...) nie są
wystawiane w ogóle:

    zlom-dev git status
    zlom-dev git log [-n N] [--graph]
    zlom-dev git branch [NAZWA]
    zlom-dev git diff [--staged]
    zlom-dev git add <ŚCIEŻKA...>
    zlom-dev git commit -m WIADOMOŚĆ
    zlom-dev git pull [REMOTE [GAŁĄŹ]]      # tylko --ff-only
    zlom-dev git push --yes [REMOTE [GAŁĄŹ]]

Push bez jawnego `--yes` jest odrzucany i nic nie jest wysyłane;
`--force`/`--delete` nie przechodzą.

Rust — `cola`, gdy dostępna, inaczej `cargo`; argumenty idą
dalej bez zmian (dla tych komend `--json` należy do narzędzia,
globalne `--json` stawiaj przed komendą):

    zlom-dev build|test|check|fmt|clippy [ARGUMENTY...]

RDZA i COLA jawnie (bez cichego fallbacku):

    zlom-dev rdza search <TEKST...>
    zlom-dev rdza info <PAKIET>
    zlom-dev rdza install --yes <PAKIET...>   # bez --yes odmowa
    zlom-dev rdza doctor|list
    zlom-dev cola build|test|check|clean|package|rebuild [ARG...]
    zlom-dev cola apk [build|check|install|run] [ARG...]
    zlom-dev cola img|iso build|verify|info [ARG...]
    zlom-dev cola doctor [ARG...]

MOULD:

    zlom-dev mould check|info|emit|run <PLIK.mould>
    zlom-dev mould translate <JĘZYK> <PLIK.mould>

## JSON

`--json` (przed komendą albo po niej dla info/doctor/git/rdza/
mould) zwraca wynik jako JSON: projekt, checki doctora albo
`{tool, program, args, exit_code, success, stdout, stderr}`
dla komend narzędziowych.

## Środowisko

`ZLOM_DEV_GIT`, `ZLOM_DEV_COLA`, `ZLOM_DEV_CARGO`, `ZLOM_DEV_RDZA`
nadpisują ścieżkę narzędzia; pusta wartość wyłącza narzędzie
(np. `ZLOM_DEV_COLA=` wymusza cargo). Przydaje się też w testach
z fałszywymi narzędziami.

Kody wyjścia: 0 ok, 1 błąd narzędzia albo doctor FAIL,
2 błąd użycia / odmowa bezpieczeństwa.
