# Architektura i granice modułów

English: [architektura.en.md](architektura.en.md)

Ekosystem to zestaw osobnych programów, nie jeden monolityczny
program. Każdy program to osobna binarka z własnym crate'em,
własnymi testami i własną dokumentacją; zakres jest duży, więc
granice poniżej są regułą, nie opisem życzeniowym: program robi
swoją rzecz i nie wchodzi w cudzą odpowiedzialność.

## Mapa programów

| Program | Odpowiedzialność | Czego NIE robi |
|---|---|---|
| `Programs/zlom` (ZLOM) | powłoka: REPL, skrypty, zadania, mux, pluginy, automatyzacja (cron/queue/notify), strażnik komend | nie jest menedżerem pakietów ani builderem; nie izoluje uruchamianych programów (patrz SECURITY.md) |
| `Programs/rdza` (RDZA) | menedżer pakietów: indeksy, instalacja, transakcje, weryfikacja podpisów, autopsy/meth | nie buduje projektów (to COLA), nie jest powłoką |
| `Programs/rdza` (COLA) | builder w miejscu cargo/make: build/test, APK, obrazy .img/.iso, backendy | nie zarządza zainstalowanymi pakietami systemu (to RDZA); wywoływana `cola <akcja>`, nigdy `rdza cola` |
| `Translations/` | tłumacze kodu 8 języków: `translate` + 56 programów język2język, wspólny IR | nie wykonuje kodu bez jawnego `--run`; nie zawiera Go/Java/PHP (te żyją tylko w CX80) |
| `Programs/mould` (MOULD) | język MOULD: `mouldc`, kształty, capability w kodzie, kompilacja przez Rust | nie jest powłoką ani menedżerem pakietów |
| `Programs/cx80` (CX80) | silnik język x11: 11 rdzeni nad wspólnym AST/IR, składnia mieszana, emit, strażnik przez zlom-ai | nie zastępuje Translations ani skryptów język2język; wykonanie przez kompilację do Rusta, nie natywne runtime'y |
| `Programs/swapsrv` (SWAPSRV) | lokalny serwer modułów/artefaktów: index programów i modułów, put/get z tokenem i zgodą, autostart | nie jest publicznym rejestrem; domyślnie tylko localhost, nie wystawia się na sieć sam |
| `Programs/zlom-ai` | offline asystent i aplikacja audytująca: testy modułów, audyt łączny i harmonogram, fixer regułami, samonauka (wagi + BM25) | nie jest modelem LLM i nie trenuje modelu; audyt to heurystyki, nie SIEM ani antywirus |
| `Programs/zlom-edit` | edytor TUI tekstu i kodu | nie jest IDE z debugerem ani serwerem LSP |
| `Programs/zlom-proc` | procesy z `/proc`, drzewo, priorytety, usługi użytkownika | nie zarządza usługami systemowymi roota |
| `Programs/zlom-db` | lokalna baza KV/tabele/config/rejestr usług | nie jest serwerem bazodanowym ani SQL |
| `Programs/zlom-dev` | centrum dev: git, build/test przez COLA/cargo, doctor | push tylko za jawnym `--yes`; nie publikuje release'ów sam |
| `Programs/zlom-usb` | urządzenia USB, mount/eject/modeswitch, wykrywanie adb/fastboot/heimdall | format tylko removable z potwierdzeniem; nie omija blokad urządzeń |
| `Programs/zlom-clover` | automat demo w terminalu, wirtualne kredyty | zero prawdziwych pieniędzy, depozytów i linków do kasyn |

Dyskretny komunikator i Przypał to osobny projekt poza tym repo
i celowo nie wchodzą w skład ekosystemu ZLOM.

## Jak programy się komunikują

- **CLI, nie ukryte zależności.** Program woła inny program jako
  proces (np. CX80 pyta `zlom-ai explain command`, zlom-ai woła
  `rdza meth analyze --json`, ZLOM ma builtin passthrough `rdza`),
  albo przez bibliotekę crate'a z tego repo (`translations`,
  `mould` jako zależności path). Brak binarki w PATH = jasny błąd
  albo udokumentowany fallback, nigdy ciche udawanie.
- **SWAPSRV index** (`swapsrv index`, `GET /index`) to spis
  programów i modułów do współdzielenia: nazwa, wersja,
  capabilities, opublikowane moduły z SHA-256. Inne programy
  pobierają index (zlom-ai bierze z niego listę do audytu,
  `zlom wrapper discover`, `cx80 index`); odczyt lokalny bez
  tokenu tylko z loopback, publikacja dalej token + zgoda.
- **Wrappery** (`Programs/wrappers/*.rdza`) opisują moduły
  autonomiczne: manifest, capabilities, publish/subscribe.
  Komunikacja wrapperów to artefakty SWAPSRV (rejestracja,
  heartbeat, ostatnia wiadomość na temat z pollingiem) z
  fallbackiem lokalnym, gdy serwer niedostępny.
- **Autostart SWAPSRV:** przy starcie programu ekosystemu hook
  sprawdza zdrowie lokalnego serwera i podnosi daemon pod lockiem,
  tylko localhost; porażka to ostrzeżenie, program działa dalej.
  Wyłączenie: `SWAPSRV_AUTOSTART=0` albo config.

## Wspólne moduły kopiowane

Trzy moduły są celowo kopiowane do programów zamiast wspólnego
crate'a, żeby każdy program budował się osobno:

- `mould_core.rs` — rdzeń MOULD obok rdzenia Rust w każdej aplikacji;
- `swapsrv_autostart.rs` — kanoniczna kopia w `Programs/common/`;
- `platform.rs` — wykrywanie platformy i możliwości.

Zasada synchronizacji: poprawka w kopii kanonicznej
(`Programs/common/`, a dla `mould_core` w programie, w którym
powstała) jest przenoszona do wszystkich kopii w tej samej paczce;
kopie mają być identyczne poza nagłówkiem programu. Rozjazd kopii
to błąd do naprawy, nie wariant.

## Reguły granic

1. Osobna binarka, osobny crate, osobne testy i dokumentacja PL+EN.
2. Rdzeń Rust + rdzeń MOULD obok siebie w każdej aplikacji.
3. COLA i RDZA to osobne programy; `cola <akcja>`, nigdy `rdza cola`.
4. Komunikacja przez CLI, index SWAPSRV albo IPC wrapperów —
   bez ukrytych zależności i bez sięgania do cudzych plików stanu.
5. Zgoda i kontrola w obie strony: nic nie wysyła, nie publikuje
   i nie zmienia cudzego systemu bez jawnej zgody użytkownika.
6. Funkcja nie jest gotowa, gdy istnieje tylko flaga albo moduł —
   liczy się weryfikacja end-to-end i uczciwe limity w docs.
