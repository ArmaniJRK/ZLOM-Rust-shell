# Changelog

## 0.1.0

- New zlom-proc program: process manager of the ZLOM ecosystem,
  Rust core + MOULD core beside it (dependencies only `../mould`
  and `../../Translations`).
- Process list from /proc (stat/status/cmdline, comm with spaces
  and parentheses), tree view (orphans and cycles do not vanish),
  top snapshot with loadavg/memory and `--json`, `show <pid>`,
  pid|cpu|mem|name sorting, `--user`, `--limit`, `--proc`.
- Background start (new session, `--log`, `--wait` with exit code),
  stop via SIGTERM with timeout and `--force` SIGKILL, kill with
  signal choice; rules: never pid 1 or the own process, other
  users' processes only after confirmation or `--yes`,
  `--dry-run` everywhere.
- Priorities: `renice` for own processes only, `nice`/`start
  --nice` sets setpriority in the child before exec.
- Services: detection of running systemd / SysV / no manager,
  `systemctl --user` by default, mutating system actions require
  confirmation, `--dry-run` shows the exact command.
- MOULD core (the mould_core pattern from SWAPSRV): embedded
  Proces/Usluga shapes, `mould check|info|emit|run file.mould`
  with time and output limits on run.
- `-h`/`--help`, `-V`/`--version`, man/zlom-proc.1, README and
  CHANGELOG PL+EN, Cargo.toml + Cargo.rdza.
- Tests: /proc fixture parsing, tree building, signal and renice
  safety rules, service detection, MOULD core, snapshot/tree/JSON
  integration and CLI smoke tests.
