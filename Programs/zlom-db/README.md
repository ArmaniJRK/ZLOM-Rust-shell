# ZLOM-DB — lokalna baza danych

[English](README.en.md)

Lokalna baza środowiska ZLOM: key-value i tabele/kolekcje w
przestrzeniach nazw aplikacji, config globalny i przestrzeni, rejestr
usług oraz historia operacji. Rdzeń Rust plus rdzeń MOULD obok niego
(jak w SWAPSRV): `zlom-db mould check|info|emit|run plik.mould`.
Zero zależności poza własnymi crate'ami `mould` i `translations`.

Baza to jeden plik `~/.zlom-db/db.rdza` (format własny: koperta JSON
`{"format":"zlom-db","version":1,...}`), prawa 0600, katalog 0700.
Ścieżkę zmienia `--db PLIK` albo zmienna `ZLOM_DB_PATH`, przestrzeń
`--ns NAZWA` albo `ZLOM_DB_NS` (domyślnie `default`).

## Użycie

    cd Programs/zlom-db && cargo build --release
    zlom-db set kolor zielony
    zlom-db get kolor
    zlom-db list [prefiks]
    zlom-db search wzorzec
    zlom-db delete kolor
    zlom-db --ns moja-aplikacja set token abc   # osobna przestrzeń aplikacji
    zlom-db ns list|create NAZWA|delete NAZWA

    zlom-db table insert uzytkownicy armani rola=root miasto=Rypin
    zlom-db table get uzytkownicy armani
    zlom-db table list [uzytkownicy]
    zlom-db table search uzytkownicy root
    zlom-db table delete uzytkownicy armani

    zlom-db config set motyw ciemny            # config globalny
    zlom-db --ns moja-aplikacja config set motyw jasny
    zlom-db config get|delete|list

    zlom-db service register swapsrv 127.0.0.1:7421 serwer modułów
    zlom-db service list|get swapsrv|remove swapsrv

    zlom-db history [ile]                      # dziennik operacji (ostatnie 1000)
    zlom-db stats
    zlom-db --json get kolor                   # wyjście JSON: {"ok":true,"result":...}

## Transakcje, backup, eksport/import

Każda mutacja idzie jedną transakcją: blokada pliku (`db.rdza.lock`,
przeterminowana po 30 s przejmowana), wczytanie, zmiana, zapis
atomowy (plik tymczasowy 0600 + fsync + rename). Błąd = rollback,
plik nietknięty. Wiele operacji naraz:

    zlom-db tx operacje.txt     # albo tx - (stdin); całość albo nic
    # set klucz wartość
    # delete klucz
    # config set klucz wartość
    # table insert tabela id pole=wartość
    # service register nazwa adres opis

    zlom-db export [plik.json]        # bez pliku: stdout
    zlom-db import plik.json          # podmiana całości
    zlom-db import plik.json --merge  # scalenie (import wygrywa przy konflikcie)
    zlom-db backup [plik]             # domyślnie backup-<unix>.json obok bazy
    zlom-db restore plik.json         # = import z podmianą

## Rdzeń MOULD

    zlom-db mould check examples/baza.mould
    zlom-db mould info examples/baza.mould
    zlom-db mould emit examples/baza.mould   # wygenerowany Rust
    zlom-db mould run examples/baza.mould    # kompilacja rustc + uruchomienie

## Limity i zasady

- Nazwy przestrzeni/tabel/usług: litery, cyfry, `_`, `-`, `.` (bez `/`).
- Klucz do 512 bajtów, wartość do 1 MiB, plik bazy/importu do 64 MiB.
- Historia trzyma ostatnie 1000 operacji (czas unix, operacja,
  przestrzeń, szczegół); wartości do historii nie trafiają.
- Cała baza wczytuje się do pamięci — to baza lokalna dla aplikacji
  ZLOM, nie serwer SQL. Brak szyfrowania: chronią prawa 0600/0700.

Man: `man/zlom-db.1`. Testy: `cargo test`.
