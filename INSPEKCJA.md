# Inspekcja repo — 2026-12-30

## Testy (cargo/rustc 1.75 na maszynie asystenta)
- Programs/zlom: 176/176 (110 unit + 4 fuzz/sandbox + 62 integracyjne), zero warningów.
- Translations: 18/18 (w tym 42 pary język2język), zero warningów.
- Programs/swapsrv: 14/14 (11 unit + 3 integracyjne), zero warningów.
- Programs/rdza: pełny cargo test niemożliwy tutaj — Cargo.lock v4
  i rust-version 1.85, cargo 1.75 za stare. Standalone rustc:
  autopsy 3/3; meth zależy od modułu autopsy (crate), osobno się
  nie kompiluje, to normalne. Pełny test u Armaniego w Termuxie.

## Uzupełnione braki
- Root .gitignore (target/, historia/audyt, moduły swapsrv, logi).
- rustfmt.toml (edition 2021, max_width 100). cargo fmt tutaj
  niedostępne (brak rustfmt), więc formatowanie kodu wykonać
  u Armaniego: cargo fmt w każdym crate.
- Programs/zlom: README.md, README.en.md, CHANGELOG, CHANGELOG.en.md.
- Translations: CHANGELOG, CHANGELOG.en.md.
- CI: dodany cargo test Programs/swapsrv (workflow dalej wyłączony,
  brak minut GitLaba).
- README PL+EN: wersja RDZA poprawiona 0.6.0 -> 0.7.0.
- Normalizacja whitespace/końców plików tekstowych.

## Stan programów
- zlom 0.5.0, rdza 0.7.0 (cola w środku), swapsrv 0.1.0,
  translations 0.2.0, deskryptor Programs/SWAPSRV.arm21 obecny.
- Grep komunikator/przypal/rdza cola: 0 trafień.
- target/ lokalnie: zlom 1.6G, Translations 2.5G — nie commitować,
  .gitignore to teraz łapie.
