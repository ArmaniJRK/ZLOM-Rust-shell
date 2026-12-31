# Inspekcja repo — 2026-12-31

English: [INSPEKCJA.en.md](INSPEKCJA.en.md)

Stan zweryfikowany na bieżącym kodzie maszyny asystenta
(cargo/rustc 1.101 z rustupa, `cargo test --offline` w każdym
crate osobno; liczby to suma wszystkich `test result` z danego
crate, unit + integracyjne + doc). Poprzednia inspekcja
z 2026-12-30 jest zastąpiona tym plikiem.

## Testy — pełne, wszystkie programy

| Program | Wersja | Passed | Failed | Ignored |
|---|---|---:|---:|---:|
| ZLOM (`Programs/zlom`) | 0.6.0-alpha.2 | 377 | 0 | 0 |
| RDZA/COLA (`Programs/rdza`) | 0.7.0-alpha.1 | 219 | 0 | 2 |
| SWAPSRV (`Programs/swapsrv`) | 0.2.0 | 64 | 0 | 0 |
| MOULD (`Programs/mould`) | 0.1.1 | 44 | 0 | 0 |
| Translations | 0.4.0 | 83 | 0 | 0 |
| CX80 (`Programs/cx80`) | 0.3.0 | 50 | 0 | 0 |
| ZLOM-AI (`Programs/zlom-ai`) | 0.2.2 | 90 | 0 | 0 |
| ZLOM-EDIT | 0.1.0 | 22 | 0 | 0 |
| ZLOM-PROC | 0.1.0 | 23 | 0 | 0 |
| ZLOM-DB | 0.1.0 | 13 | 0 | 0 |
| ZLOM-DEV | 0.1.0 | 25 | 0 | 0 |
| ZLOM-USB | 0.1.0 | 14 | 0 | 0 |
| ZLOM-CLOVER | 0.1.0 | 15 | 0 | 0 |
| **Razem** | | **1039** | **0** | **2** |

- RDZA/COLA ma w tej inspekcji pełny `cargo test` (219 passed,
  2 ignored) — wcześniej blokował go za stary cargo 1.75 wobec
  `rust-version = 1.85`; na toolchainie rustupa przechodzi cały.
- Znany wcześniej padający test fixera zlom-ai
  (`cli_buggy_app_red_then_fix_green_original_untouched`, format
  podpowiedzi rustc 1.75) na bieżącym toolchainie przechodzi;
  na starym rustc 1.75 może dalej padać.
- Wersje powyżej są z manifestów `Cargo.toml` i zgadzają się
  z README po porządkach z 2026-12-31 (Translations 0.4.0 i
  56 programów język2język, RDZA 0.7.0-alpha.1, MOULD 0.1.1).

## fmt i clippy

- `cargo fmt --check`: czysto wszędzie poza `Programs/mould`,
  `Programs/zlom-edit`, `Programs/zlom-proc`, `Programs/zlom-dev`
  (tam formatowanie odbiega od rustfmt — do wyrównania osobną
  paczką, bez zmian zachowania).
- `cargo clippy --all-targets`: czysto w RDZA/COLA, SWAPSRV,
  MOULD, Translations, CX80 i ZLOM-AI. ZLOM ma 2 znane
  ostrzeżenia (too-many-arguments w automation, collapsible-if
  w wrapper), ZLOM-CLOVER 1 ostrzeżenie manifestu (main.rs
  w dwóch targetach: binarka i alias `clover`).

## Czego ta inspekcja NIE weryfikuje

- Zachowania na prawdziwym telefonie/Termuxie (TUI, mysz/dotyk,
  sandbox full, autostart daemona pod Androidem) — to testuje
  Armani na Moto G54.
- Windows i macOS na sprzęcie — tylko compile-check
  `x86_64-pc-windows-gnu` z poprzednich paczek.
- Prawdziwych narzędzi bezpieczeństwa (ClamAV, auditd, Wazuh,
  OpenDKIM) — na maszynie asystenta niedostępne, moduły zlom-ai
  testowane na atrapach i parserach, na żywo SKIP.
- Emitów Go/Java/PHP kompilatorami tych języków (brak go/javac/php
  na maszynie asystenta) — weryfikacja parserem CX80.
- Stanu commitów/pushy na GitHubie i GitLabie — paczki stosuje
  i pushuje Armani z Termuxa, zastosowanie kolejnych paczek
  bywa niepotwierdzone do czasu jego wyjścia z terminala.

## Dokumenty powiązane

- Granice bezpieczeństwa: [SECURITY.md](SECURITY.md).
- Granice modułów: [docs/architektura.md](docs/architektura.md).
- Zależności per program: [DEPENDENCIES.md](DEPENDENCIES.md).
