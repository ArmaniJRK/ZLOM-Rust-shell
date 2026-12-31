# Changelog

## 0.1.0

- ZLOM-DB: new local database program, Rust core plus a MOULD core
  beside it (swapsrv pattern, depends on `../mould` and
  `../../Translations`, `zlom-db mould check|info|emit|run` command).
- Key-value pairs and tables/collections in per-application
  namespaces (`--ns`, default `default`), global and per-namespace
  config, service registry, operation history (last 1000).
- CRUD: set/get/delete/list/search, table insert/get/delete/list/search,
  config set/get/delete/list, service register/list/get/remove,
  ns list/create/delete, history, stats, init; `--json` output.
- File `~/.zlom-db/db.rdza` (own format: JSON envelope), mode 0600,
  directory 0700, file locking, atomic writes (temp+fsync+rename),
  transactions with rollback, including `tx file|-` (all or nothing).
- JSON backup/export/import: export, import (replace or `--merge`),
  backup, restore. `-h`/`--help`, `--version`, man/zlom-db.1,
  README and CHANGELOG in PL+EN, Cargo.toml + Cargo.rdza.
