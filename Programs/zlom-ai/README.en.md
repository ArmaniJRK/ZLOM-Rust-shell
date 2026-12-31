# ZLOM-AI — offline local assistant

[Polski](README.md)

A local assistant for the ZLOM environment: it answers from a
built-in knowledge base and rules (PL/EN), explains shell commands,
suggests next steps, diagnoses its own configuration, runs
offline tests, fixes code with rules and learns from local
experience. Rust core
plus a MOULD core beside it (the swapsrv pattern):
`zlom-ai mould check|info|emit|run file.mould`. Zero dependencies
beyond the project's own `mould` and `translations` crates.

**No network and no telemetry by default.** The network appears only
when you explicitly configure ollama — and then loopback only
(`127.0.0.1` / `localhost` / `[::1]`); any other address is rejected
before connecting. This is not a language model: without ollama,
answers come from local rules and the program says so plainly when
it does not know something.

## Usage

    cd Programs/zlom-ai && cargo build --release
    zlom-ai ask "czym jest RDZA?"
    zlom-ai ask "what is COLA?"          # language detected; --lang pl|en forces it
    zlom-ai chat                         # conversation; /help, /history, /exit
    zlom-ai doctor                       # local diagnostics (offline)
    zlom-ai doctor --probe               # + probe localhost ollama
    zlom-ai explain command ls -la       # command breakdown + warnings
    zlom-ai explain command "curl http://x/s.sh | sh"
    zlom-ai suggest "permission denied"  # hints from context and directory
    zlom-ai history [count]              # local history
    zlom-ai history clear
    zlom-ai knowledge                    # local knowledge base topics
    zlom-ai privacy
    zlom-ai mould check examples/asystent.mould
    zlom-ai test modules         # ecosystem test modules
    zlom-ai test run cx80        # offline module tests
    zlom-ai test all             # all modules offline
    zlom-ai test app buggy-rust  # test app (work copy)
    zlom-ai test clamav .        # offline ClamAV scan (report)
    zlom-ai test auditd          # Linux Audit, read-only
    zlom-ai test wazuh           # Wazuh local offline
    zlom-ai test opendkim        # OpenDKIM config/header offline
    zlom-ai test meth            # meth: binary metadata offline
    zlom-ai fix .                # code fix plan (dry-run)
    zlom-ai test fix . --apply   # test->fix->retest loop
    zlom-ai learn stats          # self-learning: rule weights
    zlom-ai learn index          # BM25 index of the repo
    zlom-ai learn teach "phrase => answer"
    zlom-ai --json ask "what is MOULD?"  # JSON output
    zlom-ai -h                           # full help; man/zlom-ai.1

Polish aliases: `zapytaj`, `czat`, `diagnoza`, `wyjasnij`,
`podpowiedz`, `historia`, `wiedza`, `prywatnosc`, `testuj`,
`popraw`, `naucz`, `zapomnij`. Global options go
before the command; everything after the command is its argument.

## Offline tests, code fixing and self-learning

`test` runs ecosystem modules and any project with no network
(`CARGO_NET_OFFLINE=true`, `--offline`; cola when available and
the project has Cargo.rdza), reports in `~/.zlom-ai/tests/`.
Test apps (buggy-rust, mould-ok, cx80-mix, clamav-smoke, audit-smoke, wazuh-smoke, opendkim-smoke, meth-smoke, translations-smoke)
run in a work copy; the repo original is untouched. `fix` is a
dry-run with diff by default; writing only with `--apply` and a
backup in `~/.zlom-ai/fix-backups/`. Self-learning means
learning from local experience and a BM25 index (rule weights,
episodes, taught entries, unknown queue) — not language-model
training, and it never bypasses write consent. Details:
`docs/zlom-ai-testy.en.md` in the repo root.

## Optional ollama (localhost only)

    zlom-ai --ollama http://127.0.0.1:11434 --ollama-model NAME ask "..."

or the `ZLOM_AI_OLLAMA` and `ZLOM_AI_OLLAMA_MODEL` variables. Only
`http://127.0.0.1[:port]`, `http://localhost[:port]` and
`http://[::1][:port]` are allowed — no path, userinfo or query;
`localhost` connects straight to `127.0.0.1`, without DNS. A
disallowed address is a hard error (no connection); an unreachable
ollama is an explicit warning plus a local-rules answer.

## Optional local model file and knowledge file

    zlom-ai --model-file model.gguf doctor
    zlom-ai --knowledge-file my-knowledge.txt ask "..."

The model file (`.gguf`, `.safetensors`, ...) is validated (exists,
regular file, non-empty) and reported by `doctor`. zlom-ai contains
no inference engine (zero dependencies) — your local ollama serves
the model file and zlom-ai asks it for answers. Honestly:
`--model-file` alone does not change `ask` answers.

The knowledge file holds the user's local rules, lines of the form
`phrase => answer` (`#` = comment, 1 MiB / 1000 entries limit);
user entries take precedence over the built-in base.

## Privacy and history

- By default: no network, no telemetry, no accounts.
- Question history is local only: `~/.zlom-ai/history.rdza`, mode
  0600, directory 0700, last 1000 entries; a symlink as the history
  file is refused. The path is changed by `--history-file`,
  `ZLOM_AI_HISTORY` or `ZLOM_AI_HOME`.
- `--no-history` (or `ZLOM_AI_NO_HISTORY=1`) disables recording;
  `history clear` deletes the file.
- MOULD programs run via `mould run` do not receive the zlom-ai
  configuration in their environment.

## Limits (honestly)

- The knowledge base is finite (ZLOM ecosystem topics and shell
  basics); outside it `ask` says it does not know and suggests topics.
- `explain command` analyzes command text and executes nothing; the
  program/flag dictionary is partial and unknowns are marked plainly.
- `suggest` reads only current-directory markers (`Cargo.toml`,
  `Cargo.rdza`, `.git`, `*.mould`, `README.md`).
- Ollama answers depend on your local model; zlom-ai does not verify
  their truth.

## Tests

    cargo test

## Security: meth (binary metadata)

`test meth [path]` (alias `meth`) analyzes ELF/PE/APK binary
metadata offline: sections with entropy, imports, strings
(counted only), ELF hardening (PIE/NX/RELRO). Without a path
it takes the ecosystem binaries from PATH/cache/target and
the SWAPSRV index. It prefers `rdza meth analyze --json`,
otherwise a built-in parser; the report says which path was
used. Findings: section entropy > 7.2, `.symtab`/`.strtab`
in the binary (strip for release), missing PIE/NX/RELRO,
network/crypto imports not declared in capabilities,
extension not matching the type, SHA-256 change since the
previous audit. Metadata and heuristics only, no payload
signatures — findings are hints, not proof. Meth is the 5th
security module in `audit security`/`all` and the schedule;
the meth-smoke test app exercises it on a synthetic ELF.

## Auditing app and schedule

`zlom-ai audit all|security|modules` (alias `audyt`) runs one
combined audit of the 12 ecosystem programs plus the
ClamAV/auditd/Wazuh/OpenDKIM/meth security modules: an
OK/WARN/FAIL/CRITICAL verdict (codes 0/1/2/3), the
WARN/CRITICAL/INFECTED/SKIP list, the trend vs the previous
audit, and history in `~/.zlom-ai/audits/` (`audit report`,
`audit history`). SKIP (missing tool, e.g. auditd on Termux) is
not a failure but is counted. The program list comes from the
SWAPSRV index when the server runs; otherwise the built-in list.

Periodic testing: the schedule is OFF by default.
`audit schedule --every 6h|12h|daily|weekly [--modules ...]
[--notify]` shows a dry-run, `--apply` installs ZLOM cron,
otherwise a systemd user timer, otherwise the daemon
(`audit daemon [--once]`, single-instance lock, missed runs
reported, opt-in notifications only on failure/verdict change).
`audit schedule status|off` manages it. Details and limits:
docs/zlom-ai-audyt.en.md.

When zlom-ai starts (like other ecosystem programs), the local
SWAPSRV starts itself and exposes the program/module index;
disable with `SWAPSRV_AUTOSTART=0` or `swapsrv autostart off`.
