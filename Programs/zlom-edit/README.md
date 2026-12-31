# ZLOM-EDIT — edytor tekstu/kodu

Edytor tekstu i kodu środowiska ZLOM. Rdzeń Rust (bufor,
undo/redo, szukaj/zamień, podświetlanie składni, bezpieczny
zapis) i rdzeń MOULD obok niego, tak jak w pozostałych
programach z `Programs/`. Zero zależności poza własnymi
crate'ami `mould` i `translations` z tego repo.

## Uruchomienie

    cd Programs/zlom-edit && cargo build --release
    ./target/release/zlom-edit plik.rs        # TUI
    ./target/release/zlom-edit nowy.mould     # nowy plik też ok

Bez terminala (TTY) `zlom-edit PLIK` nie udaje TUI — wypisuje
plik z numerami linii jak `cat`.

## TUI

Ekran alternatywny, numery linii, podświetlanie składni,
pasek statusu (plik, język, Ln/Kol, `*` = niezapisane zmiany).
Tryb raw przez zewnętrzne `stty` (Termux i Linux), poprzednie
ustawienia terminala przywracane zawsze, też przy błędzie.

| Klawisz | Akcja |
|---|---|
| strzałki, Home/End, PgUp/PgDn | ruch kursora |
| Ctrl-S | zapisz (bez nazwy: pyta o nazwę) |
| Ctrl-Q | wyjście (przy zmianach: dwa razy) |
| Ctrl-F | szukaj (następne trafienie, zawija) |
| Ctrl-R | zamień wszystkie |
| Ctrl-Z / Ctrl-Y | cofnij / ponów |
| Ctrl-K | kasuj linię (undo przywraca) |
| Ctrl-A / Ctrl-E | początek / koniec linii |
| Ctrl-T | sprawdź MOULD (kształty i capability) |
| Ctrl-L | odśwież rozmiar terminala |
| Tab | 4 spacje |

## Tryby nieinteraktywne

    zlom-edit cat [--no-number] [--color=always|never] [--lang J] PLIK
    zlom-edit highlight PLIK          # sama składnia ANSI
    zlom-edit info PLIK               # język, linie, bajty
    zlom-edit insert PLIK LINIA TEKST...
    zlom-edit append PLIK TEKST...
    zlom-edit replace-line PLIK LINIA TEKST...
    zlom-edit delete-line PLIK LINIA
    zlom-edit find [-i] PLIK WZORZEC  # linia:kolumna: treść
    zlom-edit replace [--first] PLIK STARY NOWY
    zlom-edit languages
    zlom-edit line PLIK               # komendy ze stdin

Numery linii są 1-based. `find` bez trafień i `replace` bez
zamian kończą się kodem 1 (jak grep), błąd użycia kodem 2.

Tryb liniowy (`line`) przyjmuje komendy ze stdin, więc działa
w skryptach i testach: `print`, `insert N TEKST`, `append TEKST`,
`replace N TEKST`, `replace STARY => NOWY`, `delete N`,
`find WZORZEC`, `undo`, `redo`, `save`, `info`, `quit`.
EOF albo `quit` bez `save` porzuca zmiany.

## Podświetlanie składni

Język wykrywany po rozszerzeniu (`--lang` wymusza): Rust,
MOULD (nawiasy wywołania `[]` wyróżnione), Python, JavaScript,
TypeScript, C, C++, Kotlin, Ruby, Shell, Go, Java, Markdown,
TOML/RDZA (też `Cargo.rdza`), JSON, HTML, CSS, zwykły tekst.
Kolory: słowa kluczowe, napisy, liczby, komentarze (też blokowe
przez linie), typy, wywołania funkcji, makra i lifetime'y Rusta,
atrybuty `#[...]`. Usunięcie kodów ANSI z wyniku daje dokładnie
oryginalny tekst.

## Rdzeń MOULD

    zlom-edit mould check PLIK.mould   # walidacja, kształty, capability
    zlom-edit mould info PLIK.mould    # manifest, capability, kształty
    zlom-edit mould emit PLIK.mould    # emisja źródła Rusta
    zlom-edit mould run PLIK.mould     # kompilacja rustc + uruchomienie

Wzorzec z `Programs/swapsrv/src/mould_core.rs`: źródło do 2 MiB,
prywatny katalog tymczasowy 0700, limity czasu (rustc 60 s,
program 10 s) i wyjścia (1 MiB na strumień).

## Bezpieczny zapis

- Atomowo: plik tymczasowy w tym samym katalogu (`O_EXCL`,
  0600, losowa nazwa), fsync, rename, fsync katalogu. Czytelnik
  widzi starą albo nową treść, nigdy połowę.
- Prawa istniejącego pliku zachowane; nowy plik dostaje 0600.
- Symlink: zapis odrzucony, chyba że `--follow-symlinks`
  (wtedy piszemy w kanoniczny cel, symlink zostaje).
- Plik zmieniony na dysku od otwarcia: błąd, chyba że `--force`.
- Otwarcie: tylko zwykły plik, UTF-8, bez bajtów NUL (binarki
  odrzucane), do 32 MiB. Styl końca linii (LF/CRLF) zachowany.

## Limity (uczciwie)

- Undo to migawki całego bufora (do 200 kroków); pisanie znak
  po znaku cofa się znak po znaku. Duży plik = więcej pamięci.
- Rename nie zachowuje właściciela, xattr ani ACL — tylko mode.
- Podświetlanie jest tokenizerem, nie parserem: zagnieżdżone
  komentarze blokowe Rusta i napisy raw (`r#"..."#`) mogą
  pokolorować się niedokładnie; treść pliku nigdy się nie zmienia.
- TUI potrzebuje `stty`; bez niego zostają tryby nieinteraktywne
  i `line`. Szerokość znaków liczona w znakach, nie kolumnach
  (znaki szerokie CJK/emoji mogą rozjechać kursor).
- Między sprawdzeniem symlinku a rename jest teoretyczne okno
  wyścigu (TOCTOU) w katalogu zapisywanym przez innych.
