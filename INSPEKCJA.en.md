# Repo inspection — 2026-12-31

Polski: [INSPEKCJA.md](INSPEKCJA.md)

State verified on current code on the assistant's machine
(cargo/rustc 1.101 from rustup, `cargo test --offline` in each
crate separately; counts sum every `test result` of the crate,
unit + integration + doc). This file replaces the 2026-12-30
inspection.

## Tests — full, every program

| Program | Version | Passed | Failed | Ignored |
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
| **Total** | | **1039** | **0** | **2** |

- RDZA/COLA has a full `cargo test` in this inspection (219
  passed, 2 ignored) — previously blocked by cargo 1.75 being
  older than `rust-version = 1.85`; on the rustup toolchain it
  passes whole.
- The previously failing zlom-ai fixer test
  (`cli_buggy_app_red_then_fix_green_original_untouched`, rustc
  1.75 hint format) passes on the current toolchain; it may
  still fail on old rustc 1.75.
- Versions above come from the `Cargo.toml` manifests and match
  the README after the 2026-12-31 cleanup (Translations 0.4.0
  and 56 language2language programs, RDZA 0.7.0-alpha.1,
  MOULD 0.1.1).

## fmt and clippy

- `cargo fmt --check`: clean everywhere except `Programs/mould`,
  `Programs/zlom-edit`, `Programs/zlom-proc`, `Programs/zlom-dev`
  (formatting drifts from rustfmt there — to align in a separate
  package, no behaviour change).
- `cargo clippy --all-targets`: clean in RDZA/COLA, SWAPSRV,
  MOULD, Translations, CX80 and ZLOM-AI. ZLOM has 2 known
  warnings (too-many-arguments in automation, collapsible-if in
  wrapper), ZLOM-CLOVER 1 manifest warning (main.rs in two
  targets: the binary and the `clover` alias).

## What this inspection does NOT verify

- Behaviour on a real phone/Termux (TUI, mouse/touch, sandbox
  full, daemon autostart under Android) — Armani tests that on
  the Moto G54.
- Windows and macOS on hardware — only the
  `x86_64-pc-windows-gnu` compile-check from earlier packages.
- Real security tools (ClamAV, auditd, Wazuh, OpenDKIM) —
  unavailable on the assistant's machine; zlom-ai modules are
  tested with fakes and parsers, live SKIP.
- Go/Java/PHP emits compiled by those languages' compilers (no
  go/javac/php on the assistant's machine) — verified by the
  CX80 parser instead.
- Commit/push state on GitHub and GitLab — Armani applies and
  pushes packages from Termux; application of successive
  packages can stay unconfirmed until his terminal output.

## Related documents

- Security boundaries: [SECURITY.en.md](SECURITY.en.md).
- Module boundaries: [docs/architektura.en.md](docs/architektura.en.md).
- Dependencies per program: [DEPENDENCIES.en.md](DEPENDENCIES.en.md).
