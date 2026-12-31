# Changelog

## 0.1.0

- ZLOM-DEV: dev center, Rust core + MOULD core beside it
  (`mould_core`, swapsrv pattern; dependencies `../mould`,
  `../../Translations`), `mould check|info|emit|run` and
  `mould translate <language>` subcommands.
- Project detection walking up directories: Cola.rdza,
  Cargo.rdza, Cargo.toml (legacy OdRdza.rdza); `info` and
  `doctor` (manifests and their mismatches, layout,
  README/CHANGELOG/man, git branch and dirty entries,
  tool versions, builder).
- Git wrappers: status/log/branch/diff/add/commit/pull
  (--ff-only)/push; push only with an explicit `--yes`,
  no --force; destructive git commands are not exposed.
- build/test/check/fmt/clippy via cola when available,
  otherwise cargo; explicit `cola build|test|apk|img|iso|...`
  shortcuts with no silent fallback.
- RDZA: search/info/doctor/list, install only with `--yes`.
- `--json` for info/doctor/git/rdza/cola/build/mould info,
  `--dir/-C`, `-h/--help`, `-V/--version`, man/zlom-dev.1.
- Tool overrides via ZLOM_DEV_GIT/COLA/CARGO/RDZA
  (empty value disables a tool); tests with fake tools
  and a temporary git repository.
