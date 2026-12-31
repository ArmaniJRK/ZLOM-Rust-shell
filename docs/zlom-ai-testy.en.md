# ZLOM-AI: offline tests, code fixing and self-learning

[Polski](zlom-ai-testy.md)

zlom-ai 0.2.0 gained test modules, test apps, a code fixer and
offline self-learning. Everything works with no network and no
ollama; writing code only with consent (`--apply`, backup).

## Offline tests

    zlom-ai test modules            # ecosystem modules and commands
    zlom-ai test run cx80           # one module
    zlom-ai test all [--fail-fast]  # all modules
    zlom-ai test [path]             # any project
    zlom-ai test report             # last report

Command choice: `cola test --offline` when cola is available
and the project has `Cargo.rdza`/`Cola.rdza`; otherwise
`cargo test --offline`. The child environment has
`CARGO_NET_OFFLINE=true`, proxies removed, time
(`ZLOM_AI_TEST_TIMEOUT_SECS`, default 1800 s) and output limits.
Offline means no network: dependencies must already be cached.
Per-module result: passed/failed/ignored, time, failed test
names, first error lines, verdict and exit code; `--json` for
machine output. Reports land in `~/.zlom-ai/tests/`
(0600/0700). The repo root is detected upward or via
`--root REPO_DIR`.

Modules: zlom, rdza-cola, mould, translations, swapsrv, cx80,
zlom-edit, zlom-proc, zlom-db, zlom-dev, zlom-ai, zlom-usb.

## Test apps

    zlom-ai test apps
    zlom-ai test app buggy-rust [--apply]

buggy-rust (deliberate Rust bugs), mould-ok (MOULD check/run),
cx80-mix (CX80 check/run when cx80 is available, else SKIP),
translations-smoke (py/rust/mould round trips). Always a work
copy in `~/.zlom-ai/test-apps-work/`; the repo original
(`Programs/zlom-ai/test-apps/`) is untouched and excluded from
the cargo package via `package.exclude`.

## Code fixing

    zlom-ai fix [path]                          # dry-run: plan + diff
    zlom-ai fix [path] --apply                  # write + backup + retest
    zlom-ai fix [path] --only fmt,clippy,compiler
    zlom-ai test fix [path|app NAME] [--apply] [--rounds N]

Dry-run by default, writes nothing. `--apply` first backs up
candidates to `~/.zlom-ai/fix-backups/<timestamp>/` (restore
command in the report), then fixes, retests and reports whether
it helped; still red is said plainly. Offline rules: rustc
diagnostics (missing mut/semicolon, println without `!`,
`=` instead of `==`, typos with rustc suggestions, unused
imports/variables), pattern scans, MOULD `()` -> `[]`, CX80
duplicate functions report-only, `cargo fmt`, optionally
`cargo clippy --fix --offline` only with `--only clippy` and
`--apply`. Limits: max 200 files of 512 KiB, .rs/.mould/.cx80
only, no target/.git, symlinks and escaping the project are
rejected. These are rules, not a model: the fixer will not
invent business logic.

## Offline self-learning

Learning from local experience and a knowledge index —
**not language-model training**.

    zlom-ai learn stats
    zlom-ai learn index [dir]         # BM25 index of the repo
    zlom-ai learn teach "phrase => answer"
    zlom-ai learn forget <phrase|--all>
    zlom-ai learn unknown
    zlom-ai learn good|bad
    zlom-ai learn export|import file.rdza

Memory in `~/.zlom-ai/learning/` (0700/0600, limits and
rotation): test/fix episodes with generalized error signatures
(no paths, lines or variable names), feedback, unanswered
questions, taught entries, the index. Secrets are redacted
before writing. Every fixer rule has a weight: success +,
failure -, Laplace smoothing, slow decay (half after 30 days).
Fix plans are sorted by learned effectiveness for the signature
and language; epsilon exploration only affects proposal order
in dry-run, never auto-writing — `--apply` and consent still
apply. Fix reports show "learned rule effectiveness X: 7/9"
when data exists.

The BM25 index (own implementation, zero dependencies) scans
README/man/docs/CHANGELOG and code comments, incrementally by
file hashes. `ask`: safety rules and built-in/taught rules
first, then the index with its source file, and when it does
not know it saves the question to the unknown queue and says so
plainly. Taught entries beat the index, but not safety rules.

## Security: ClamAV, auditd, Wazuh, OpenDKIM (0.2.1)

    zlom-ai test clamav [path] [--quarantine DIR]
    zlom-ai test auditd [--since today] | test auditd rules [--apply]
    zlom-ai test wazuh [--alerts FILE] | test wazuh rules [--apply]
    zlom-ai test opendkim [--config FILE] [--message FILE.eml] [--dns]
    zlom-ai test opendkim config [--apply]

All offline and read-only by default; reports in
`~/.zlom-ai/tests/` (0600), `--json`, self-learning episodes
without file/log/alert contents. Missing tool/installation
or permissions mean SKIP with a hint (codes: ClamAV/auditd/
OpenDKIM OK=0, INFECTED/WARN=1, ERROR=2, SKIP=3; Wazuh OK=0,
WARN=1, CRITICAL=2, ERROR=3, SKIP=4).

- ClamAV scans with the local signature database and never
  calls freshclam (update manually, online); report-only by
  default, quarantine only via `--quarantine` (0700, log, no
  overwriting). Detection quality = the database and its age.
- auditd: status/rules/events, anomalies (failed logins, exec
  from /tmp, /etc/passwd|shadow|sudoers changes, enabled 0).
  ZLOM rules dry-run; `--apply` with a backup. Termux without
  root: SKIP stated plainly; a heuristic, not a SIEM.
- Wazuh: local agent/manager files and commands only, no API/
  dashboard/network; alerts.json by level/group, FIM/SCA/auth.
  XML rules dry-run; `--apply` with a backup, restart never
  automatic. client.keys never read.
- OpenDKIM (assumption: "OpenDKM" = OpenDKIM, to be corrected
  if wrong): config, key permissions by metadata (contents
  never read), DKIM-Signature format offline; selector DNS
  record only with explicit `--dns`. Never generates keys,
  never restarts services. Full DKIM verification needs DNS
  and MTA canonicalization; this does not replace a mail
  sending test.
