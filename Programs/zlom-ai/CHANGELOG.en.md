# Changelog

## 0.2.1

- Auditing app: `zlom-ai audit all|security|modules` (alias
  `audyt`; note: `audyt` is no longer an auditd alias, auditd
  stays `test auditd`/`zlom-ai auditd`) — combined audit of the
  12 programs + ClamAV/auditd/Wazuh/OpenDKIM, verdict, trend,
  history in ~/.zlom-ai/audits/, SKIP counted, not a failure.
  Periodic-testing schedule off by default: `audit schedule
  --every 6h|12h|daily|weekly [--apply]` (ZLOM cron/systemd
  user timer/daemon), `audit daemon [--once]`, opt-in
  notifications. Program list from the SWAPSRV index with a
  fallback. Docs: docs/zlom-ai-audyt.en.md.
- SWAPSRV autostart when zlom-ai starts (shared
  swapsrv_autostart module, copy from Programs/common) and an
  index client; disable with SWAPSRV_AUTOSTART=0.

- Security modules in the testing app (offline, read-only by
  default, missing tool = SKIP): ClamAV (`test clamav`,
  explicit quarantine, freshclam never automatic), auditd
  (`test auditd`, ZLOM rules dry-run/`--apply` with backup),
  Wazuh (`test wazuh`, local files/alerts without API, XML
  rules dry-run) and OpenDKIM (`test opendkim`, config/key
  permissions by metadata/DKIM-Signature header, DNS only
  with `--dns`; assumption: "OpenDKM" = OpenDKIM). Test apps
  clamav-smoke (EICAR only in the work copy), audit-smoke,
  wazuh-smoke, opendkim-smoke. Modules listed in
  `test modules`; `test all` treats SKIP as not-a-failure.
  doctor/knowledge/suggest/wrapper/man updated.

## 0.2.0

- Offline tests: `zlom-ai test modules|run <module>|all|[path]`
  (CARGO_NET_OFFLINE=true, --offline; cola test when cola is
  available and the project has Cargo.rdza), result parser,
  reports in ~/.zlom-ai/tests/, `test report`, alias `testuj`.
- Test apps in test-apps/ (buggy-rust, mould-ok, cx80-mix,
  translations-smoke) run in a work copy under
  ~/.zlom-ai/test-apps-work/, repo original untouched,
  package.exclude in Cargo.toml.
- Code fixing: `zlom-ai fix` dry-run with diff by default,
  writing only with --apply and a backup in
  ~/.zlom-ai/fix-backups/, rustc/pattern/MOULD [] rules, CX80
  report-only, cargo fmt, clippy --fix only with --only clippy;
  `test fix` loop, max 3 rounds. Alias `popraw`.
- Offline self-learning (not model training): episode memory
  in ~/.zlom-ai/learning/ with secret redaction and rotation,
  rule weights (Laplace, decay), proposals sorted by
  effectiveness, incremental BM25 repo index, learn
  teach/forget/unknown/good/bad/stats/export/import.
- doctor shows cargo/cola/rustc/cx80 for offline tests;
  suggest offers test/fix on compile errors; knowledge topics
  offline tests, code fixing, self-learning.

## 0.1.0

- CX80 knowledge topic (the x8 language): `zlom-ai ask "what is
  CX80?"` answers that it is the all-languages-in-one-program
  package and zlom-ai is its guardian (cx80 check/guard).

- ZLOM-AI: new offline local assistant program, Rust core + MOULD
  core beside it (the swapsrv pattern, `../mould` and
  `../../Translations` dependencies, `zlom-ai mould check|info|emit|run`).
- No network and no telemetry by default: answers from a local
  PL/EN knowledge base and rules (`ask`, `chat`), an honest fallback
  outside the base, an optional user knowledge file
  (`--knowledge-file`, `phrase => answer` lines).
- `explain command`: shell command breakdown (program, flags,
  arguments, pipes, redirections) and warnings about dangerous
  patterns (rm -rf, curl | sh, dd to a device, mkfs, chmod 777,
  git push --force, fork bomb). Nothing is executed.
- `suggest`: next-command hints from error context and
  current-directory markers; `doctor [--probe]`: local diagnostics
  (network/ollama, model, knowledge, history, MOULD core).
- Optional ollama only after explicit configuration and loopback
  only (`--ollama http://127.0.0.1:11434`, `--ollama-model`); other
  addresses rejected before connecting, localhost without DNS. An
  optional local model file (`--model-file`) is validated and
  reported by doctor; inference is done by local ollama (no
  built-in engine).
- Local history `~/.zlom-ai/history.rdza` (0600, directory 0700,
  last 1000 entries, symlinks refused), `--no-history`,
  `history [count]|clear`. `--json` output, Polish aliases,
  `-h`/`--help`, `--version`, man/zlom-ai.1, README and CHANGELOG
  PL+EN, Cargo.toml + Cargo.rdza, examples/asystent.mould example.
