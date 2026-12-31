# ZLOM — a shell in Rust

ZLOM is a bash/sh-like shell written entirely in Rust.
The shell itself has zero external dependencies — the only
exceptions are this repository's own crates (`translations` from
`Translations/` and `mould`), so building `Programs/zlom` requires
those directories in the repo. That is the shell's independence,
not the whole platform's: other components have their own
requirements (RDZA/COLA alone uses crates.io crates, other programs
have optional per-feature tools) — the full list is in
[DEPENDENCIES.en.md](DEPENDENCIES.en.md). Signals, process groups and termios go through our own
libc FFI (`Programs/zlom/src/sys.rs`), no `libc` crate — it builds
offline anywhere cargo runs (Linux, Termux).

## Programs in this repository

- `Programs/zlom` — ZLOM shell 0.6.0-alpha.2 (login shell `-l`/`--login`, as Termux after `chsh`) (smart suggestions, mux
  multiplexer, sandbox full/limits/off, Plugin API 2.0,
  Doctor/Watch/Session/Sysmon).
- `Translations/` — code translators 0.4.0, 56 language2language
  programs, shared IR, type analysis, conformance tests.
- `Programs/rdza` — RDZA 0.7.0-alpha.1 package manager like apt/pkg,
  archives .deb/.tar.*/.zip/.rpm/.apk and more, autopsy and meth
  metadata analysis, COLA program in place of cargo/make.
- `Programs/swapsrv` — SWAPSRV two-way module server (put/get),
  nikto audit and burp proxy-audit of your own server.
- Small features from the bug hunt: `zlom doctor --fix`
  (configs/directories/permissions/stale mux sockets),
  `cola watch` (rebuild on file changes), RDZA .deb/.tar
  installs from the Termux index, `mouldc repl`, translators
  from a stdin pipe (`echo code | py2rust --run`, `-o -` to
  stdout).

- `Programs/zlom-edit` — ZLOM-EDIT text/code editor, syntax
  highlighting, MOULD and Rust integration.
- `Programs/zlom-proc` — ZLOM-PROC process manager: tree,
  priorities, service control.
- `Programs/zlom-db` — ZLOM-DB local database: config, history,
  service registry, app data.
- `Programs/zlom-dev` — ZLOM-DEV dev center: git, Rust build/tests,
  diagnostics, RDZA/COLA integration.
- `Programs/zlom-ai` — ZLOM-AI 0.2.2 offline local assistant
  and auditing app; offline module/test-app tests, a combined
  audit of the programs + ClamAV/auditd/Wazuh/OpenDKIM/meth with a
  trend and a periodic-testing schedule (off by default),
  rule-based code fixing (dry-run/--apply with backup) and
  self-learning from experience and a BM25 index (not model
  training). Docs: docs/zlom-ai-testy.en.md,
  docs/zlom-ai-audyt.en.md.
- `Programs/zlom-usb` — ZLOM-USB USB device management.
- `Programs/zlom-clover` — ZLOM-CLOVER 0.1.0, demo slot 5x3 in
  the terminal: 25 lines, WILD/WILD x2, clovers +3 free spins,
  HOLD AND WIN with balls and demo jackpots. Virtual credits
  only, offline RTP simulation.
- `Programs/cx80` — CX80 0.3.0, the x11 engine: gets everything,
  writes everything (the CX80 name stays). 11 language cores over
  a shared AST/IR (go/java/php only in CX80),
  syntax mixed in one program and one namespace, zlom-ai
  guardian (check/guard), emit to every language, syntax map,
  core self-test. Docs: docs/cx80.en.md, docs/cx80-silnik.en.md.
  Translations language2language scripts and translate stay
  unchanged.
- ZLOM automation: `cron`, `queue`, `notify` error notifications.
- Wrapper modules via SWAPSRV: `zlom wrapper run <module>`,
  registration/heartbeat/IPC, local fallback. Docs: docs/wrappers.en.md.
- `SECURITY.md` — security boundaries (what protects, and what
  does not) and the audit of all programs, `docs/audit.md` reports.
- [docs/architektura.en.md](docs/architektura.en.md) — program map,
  responsibilities and module boundaries, CLI/index/IPC communication.
- [DEPENDENCIES.en.md](DEPENDENCIES.en.md) — dependencies to install before building:
  Termux, Debian and Windows, optional tools per program.
  Polski: [DEPENDENCIES.md](DEPENDENCIES.md).

Branch state: `main` contains the Backend-cola merge (RDZA, COLA,
SWAPSRV); further work goes on main. Extension rule: files output
by rdza or cola get the `.rdza` extension by default (opt out with
`--keep-extension` / `RDZA_KEEP_EXTENSION=1`).

## Programs/rdza — RDZA package manager

`Programs/rdza/` holds RDZA 0.7.0-alpha.1, a package manager written
entirely in Rust (binary `rdza`). It uses Translations
automatically: an application package in Python, Kotlin, Node.js,
C, C++ or Ruby is translated to Rust on install, compiled with
rustc and run as a binary (`rdza run`), no interpreter needed.
Disable with `RDZA_NO_AUTOTRANSLATE=1`. `rdza translate
[--from LANG] [--to LANG] [FILE]` translates any file. The `rdza`
builtin in ZLOM finds the bundled
`Programs/rdza/target/release/rdza` when it is not in PATH.
Build: `cd Programs/rdza && cargo build --release` (first build
downloads dependencies, needs network).

RDZA 0.5.0 adds (module `Programs/rdza/src/polish.rs`): installed-set
snapshots (`snapshot create|list|restore|delete`), `why`, `size`,
offline `bundle export|import` with a SHA-256 manifest, an Ed25519
keyring (`key add <file.pub>`, full/marginal trust), `audit
--network|--licenses`, `graph [--dot]`, `gc`, declarative `apply
<profile.rdza>`, `verify`, and a transaction log
`~/.rdza/audit.log` (0600) behind `rdza history`. Details:
`Programs/rdza/README.en.md`.



## Architecture: Rust core, auto-translation, Tor/HTTPS transport

The principle (Armani, 2026-12-30): **every program has a Rust
core, and the Rust core automatically translates all other
languages to Rust**. Everything else is an add-on.

- Rust core everywhere: the `Programs/zlom` shell (pure Rust, own
  FFI, zero dependencies beyond this repo's Translations crate),
  the `Programs/rdza` package manager (Rust) and `Translations/`
  (Rust, zero dependencies, works offline — no network needed).
- Auto-translation to Rust on language conflict: Translations
  converts Python, Kotlin, Node.js/JavaScript, C, C++ and Ruby
  to Rust automatically — in ZLOM when executing a file
  (`./script.py`, `source file.rb`, foreign shebang; a shebang
  interpreter present in PATH runs natively), and in RDZA when
  installing an application package (manifest language, entrypoint
  extension or its shebang). Disable with
  `ZLOM_NO_AUTOTRANSLATE=1` / `RDZA_NO_AUTOTRANSLATE=1`.
  Coverage: all six languages in both programs (extensions
  .py .kt/.kts .js/.mjs .c .cpp/.cc/.cxx .rb, shebangs
  python/ruby/node/kotlin/tcc).
- Tor/HTTPS transport: RDZA downloads indexes and archives over
  HTTPS (rustls), optionally through Tor (SOCKS5, DNS through Tor
  too): `rdza transport-tor on|off|auto|status|test`, globally
  `rdza --tor|--no-tor|--tor=auto <command>`, config
  `transport { tor = auto socks5 = "127.0.0.1:9050" }`,
  `RDZA_TOR=1|0|auto`. .onion addresses always go through Tor
  (http allowed only for .onion), and `tor_required = true`
  closes the fallback: no Tor means an error, never clearnet.
  In ZLOM the `tor on|off|status [host:port]` builtin exports
  `ALL_PROXY=socks5h://127.0.0.1:9050` and `RDZA_TOR=1` to child
  commands (curl/wget/rdza); plain HTTPS works as before.

The code lives in the `Programs/zlom/` directory.

## Building and running

In Termux or on any Linux:

cd Programs/zlom
cargo build --release
./target/release/zlom

Modes:

- `zlom` — interactive REPL with its own line editor: arrow keys,
  history up/down, Ctrl-A/E/K/U/W/L, Home/End/Delete, Tab completes
  commands (builtins, functions, aliases, PATH) and file paths
  (second Tab lists candidates), Ctrl-C cancels the line, Ctrl-D on
  an empty line exits. Multi-line continuations with PS2.
  Sources `~/.zlomrc` at startup (see Security).
- `zlom -c "command" [name [args]]` — run one command.
- `zlom script.zlom [args]` — run a script.
- `zlom --unsafe` — disable the destructive-command guard.
- `zlom --help`, `zlom --version`.

The exit code is the last command's status.
REPL history is saved to `~/.zlom_history` (0600, `ZLOM_HISTSIZE`
cap, default 1000) and shared across mux panes/sessions and
separate shells: appends and trimming run under an `flock` lock
(`~/.zlom_history.lock`), consecutive identical commands are
deduplicated (also across panes), and before each prompt the
shell picks up entries from other panes without a restart
(`history -c` is not undone). `history`, `!!`, `!n` work like
in bash.

Tests:

cd Programs/zlom
cargo test

## What works (0.5.0 + Unreleased)

- Language: functions (local, return, recursion), `for`/`while`/
  `until`/`select`, `if`/`case`, command substitution `$(...)` and
  process substitution `<(...)`, arithmetic `$((...))` and
  `((...))`, arrays, positional parameters, heredoc/herestring,
  `[[ ... ]]`, `printf`, `read`, `set -e/-u/-x`, `set -o pipefail`,
  multi-line constructs.
- Quoted words and escapes, comments, `$VAR`, `${VAR...}`, `$?`,
  `$$`, `$!` expansion, tilde, word splitting, glob `* ? [...]` in
  every path component plus `**`.
- Operators: `|`, `|&`, redirects `> >> < 2> 2>> &> <>`, `;`,
  `&&`, `||`, background `&`, negation `!`.
- Job control: the interactive shell ignores SIGINT/SIGTSTP/
  SIGTTIN/SIGTTOU, children get default dispositions and their own
  process groups, the terminal goes to the foreground job
  (tcsetpgrp). Ctrl-C kills the command, not the shell; Ctrl-Z
  stops a job (`jobs` shows Running/Stopped/Done), `bg` resumes in
  background, `fg` brings it back, job notifications before prompt.
- Builtins: cd, pwd, echo, export, unset, env, set, exit, help,
  history, alias/unalias (same-line alias works after `;`),
  source/., true, false, test/[, which, type, jobs, fg, bg, wait,
  kill (built-in, kill(2), %job = whole group), disown,
  pushd/popd/dirs, local/declare/typeset/readonly, shift, return,
  break/continue, let, read, printf, mapfile, umask, eval, exec,
  command, builtin, time, hash, trap, translate.
  Builtins work in pipelines and with redirects.
- `translate`: Rust/Python/Kotlin/JavaScript/C/C++/Ruby code
  translation via the `Translations` crate: `translate file.py`
  (to Rust), `translate --to python file.rs`, stdin with `--from`,
  `-o file`, and `translate --run file.py [args]` — translates to
  Rust, compiles with rustc in a private temp dir (0700) and runs
  it with arguments, propagating the exit code. See
  `translate --help`, `Translations/README.en.md`.
- External commands via PATH; not found = 127, permission
  denied = 126.
- Interactive: fish-style history autosuggestions (grey ghost
  text, Right arrow accepts, `ZLOM_NO_SUGGEST=1` disables), live
  syntax highlighting (existing command green,
  `ZLOM_NO_COLOR`/`NO_COLOR` disables), prompt themes
  `ZLOM_THEME=plain|color|minimal`, right prompt with time and
  git branch (`ZLOM_NO_RPROMPT=1` disables), Ctrl-R incremental
  history search.
- Smart suggestions (Unreleased, `src/suggest.rs`): Tab completes
  commands and arguments, subcommands and flags of known tools
  (git, cargo, rdza, cola, swapsrv), RDZA packages, history words;
  ghost text from history or the single candidate; typo recognition
  via Damerau-Levenshtein distance ("did you mean `git`?").
  Disable with `ZLOM_NO_SUGGEST=1`. Candidates are also generated
  from the `man/*.1` pages (commands, subcommands and nested
  subcommands from the synopsis, flags from the synopsis and the
  OPTIONS section; directories as for the `man` builtin:
  `$ZLOM_MAN_DIR`, `./man`, relative to the binary,
  `~/.local/share/man/man1`, `$PREFIX/share/man/man1`, cache
  refreshed when a page changes) and merged with the hand-written
  tables, which remain the fallback when no man pages exist.
- Multiplexer (Unreleased, `src/mux.rs`): `zlom mux new|attach|
  list|kill`, a session is a project/directory, PTY panes, detach
  and reattach without losing processes, Ctrl-B prefix (`%`
  vertical, `"` horizontal, `o` next, `c` new, `x` close, `d`
  detach). Honest limits vs tmux in `Programs/zlom/README.en.md`.
- User-chosen sandbox: `--sandbox=full|limits|off` (also
  config/env) in ZLOM and RDZA/COLA. Full means namespace/chroot/
  seccomp isolation or a clear error, never a silent downgrade;
  on Termux/Android full is usually unavailable (SELinux), then
  limits is the conscious choice. See `SECURITY.en.md`.
- Language 0.3.0: associative arrays `declare -A`, nameref
  `declare -n`, extglob in glob/case/`[[ == ]]`, `coproc`,
  `read -s/-p/-t`, alias after `&&`/`||`/`|` in the same line,
  `BASH_REMATCH` capture groups from an own regex engine,
  `printf -v` into maps/elements, `rdza` builtin passthrough.
- Plugins: `~/.zlom/plugins/*.zlom` sourced at interactive
  startup in sorted order with the same ownership check as
  `.zlomrc`; `ZLOM_NO_PLUGINS=1` disables.
- Script sandbox: `zlom --sandbox [--timeout N] [--clean-env]
  script` — resource limits, timeout killing the process group,
  optional clean environment. Limits, not namespace isolation.
- Opt-in audit: `ZLOM_AUDIT=1` or a path, timestamped commands
  in a 0600 file. Benchmarks: `cargo run --release --example
  bench`; parser fuzz tests in `tests/fuzz.rs`.

- Modules from RDZA compiled into the shell (0.4.0): the
  `.rdza` format, TUI and i18n. Configuration
  `~/.zlom/config.rdza` in the .rdza format, loaded at REPL
  startup with the same ownership/permission check as `.zlomrc`;
  environment variables override the file, a malformed file
  warns and the shell still starts. The `config` builtin shows
  the effective configuration, `config init` writes an example
  (0600), `config edit` opens `$EDITOR`, `config path` prints
  the path:

shell {
    theme = "color"
    prompt = "MINE:\\w$ "
    history_size = 2000
    suggest = true
    highlight = true
}
alias {
    ll = "ls -la"
}
env {
    EDITOR = "nano"
}
plugins {
    enabled = true
}

- i18n: shell messages in Polish or English, `ZLOM_LANG=pl|en`,
  then `LANG`, Polish by default (unlike RDZA, where English
  was the default). Coverage: command errors, the guard, job
  notifications, the help heading, CLI options, config/TUI;
  builtin descriptions in `help` stay Polish.
- `tui`: full-screen browser from RDZA (no crossterm, ANSI +
  own FFI): History / Files / Jobs tabs (Tab, 1/2/3), `/`
  searches history, Enter runs the command or cds into a
  directory, `q`/Esc exits. Requires a terminal.

Examples:

echo hello $USER | tr a-z A-Z
for i in 1 2 3; do echo $i; done
x=$(echo substitution); echo $((6*7))
sleep 5 & jobs; fg
translate --run program.py

## Translations 0.4.0 — shared IR

The translator covers a language subset, not full compatibility.
IR 0.3.0: lists, dictionaries, indexing, for-each, IR-known
methods, math functions, basic try/except/throw; type analysis
(list element, dict key/value, int+float promotion, return types);
errors with line, column and construct name; execution-result
conformance tests (`tests/conformance.rs`) and a compatibility
matrix in `Translations/README.en.md`. The 42 language2language
programs keep working.

## Auto-translation on language conflict

The language-to-language commands (`py2rust`, `rust2py`, ... —
56 programs from `Translations/`, every direction) run
automatically when a language conflict occurs, i.e. when you
directly execute a foreign-language file:

./script.py
script.py
zlom script.py
source script.py

The shell invokes the `py2rust --run` equivalent itself:
translates to Rust, compiles with rustc in a private temp
directory and runs it, with arguments and exit code.
Extensions: `.py .rb .js .kt .kts .c .cpp .cc .cxx` (also `.rs`).
Exception: a file with a shebang for its own interpreter present
in PATH (e.g. `#!/usr/bin/env python3`) runs natively with that
interpreter. Disable with `ZLOM_NO_AUTOTRANSLATE=1` — then a clear
error names the manual command. `source` of a foreign file runs
it in a subprocess (shell variables unchanged). When a command is
not found but a file with that name and a foreign extension exists
in the current directory or PATH, the shell hints the exact
command but does not auto-run — auto-run is only for an explicitly
named file. No auto-translation in the background (`&`).

## Security

Security audit of all programs (2026-12-30): `SECURITY.en.md`
report and `docs/audit.md` in each program. SWAPSRV: constant-time
token, connection/body limits, traversal and symlinks, verified
HMAC signatures. ZLOM: guard bypasses, plugin/config trust.
RDZA/COLA: package traversal, safe archive extraction, maintainer
script consent separate from `RDZA_YES`. Translations: nesting
limits, interpolation escaping.

The guard is a seatbelt, not a sandbox: a shell cannot isolate the
programs it runs, and the guard only sees a simple command after
expansion — not the insides of scripts or other programs.

- Destructive-command guard: `rm -rf /`, `rm -rf ~`, `rm -rf /*`,
  `rm -rf .` in home/root, `mkfs*`, `dd of=/dev/...`, fork bomb
  `:(){ :|:& };:`, `chmod -R 777 /`, redirect `> /dev/sdX|nvme...`.
  Interactively it asks yes/no; in a script it warns on stderr and
  proceeds, unless `ZLOM_STRICT=1` (refuse). `ZLOM_UNSAFE=1` or
  `--unsafe` disables it. `rm -rf ./build` passes.
- `~/.zlom_history` is always 0600. `~/.zlomrc` runs only if owned
  by you and not group/world-writable — otherwise a warning and skip.
- `translate --run`: private temp dir 0700 with an unpredictable
  name, O_EXCL 0600 files, and a warning that translated code runs
  with your privileges.
- PATH with an empty entry or `.`: warning at interactive startup;
  command lookup (which/type/completion) never silently takes
  commands from the current directory.
- Command substitution and pipelines use pipe(2), not temp files;
  the only temp files (history, translate) are O_EXCL 0600.
- `set -u` (error on unset variable) and `set -e` (exit on error)
  work; scripts should enable both.

## Honest limits

- `[[ =~ ]]` regex: own subset engine, POSIX longest match, no
  backreferences or lookaheads; pathological patterns step-limited.
- `trap` covers every catchable signal plus EXIT and ERR
  (`trap '' SIGNAL` ignores, `trap - SIGNAL` removes, `trap -p`
  lists); subshells reset traps like bash, ignored signals stay
  ignored. Syntax errors carry line and column
  (`linia 3, kolumna 10: ...`), also in multi-line scripts.
  Redirections: `exec {fd}>file` (allocates a free fd >= 10 into
  the variable), `read -u N`, validated `<&N`/`>&N`, `PIPESTATUS`,
  `$BASHPID`. An alias shadowing an existing command
  defined inside a compound construct won't apply there.
- Coproc: one per name, CLOEXEC fds.
- Sandbox is resource limits and timeout, not isolation: no
  namespaces, same user/cwd/network. RLIMIT_AS may be rejected on
  some Androids; other limits still apply.
- Editor: lines longer than the terminal can misplace the cursor;
  highlighting is lexical, not a full parse.
- `translate` covers a language subset; `--run` needs rustc.
- Not tested on a real Termux/Android device for this version.

## Layout

- `Programs/zlom/src/main.rs` — modes, REPL, prompt, history.
- `Programs/zlom/src/editor.rs` — line editor and Tab completion.
- `Programs/zlom/src/sys.rs` — FFI: signals, process groups, termios.
- `Programs/zlom/src/guard.rs` — security guard.
- `Programs/zlom/src/history_file.rs` — persistent history, 0600.
- `Programs/zlom/src/translate_cmd.rs` — the `translate` builtin.
- `Programs/zlom/src/lexer.rs` — tokenizing, quotes, `$...`.
- `Programs/zlom/src/parser.rs` — command grammar.
- `Programs/zlom/src/expand.rs` — tilde, variables, word splitting, glob.
- `Programs/zlom/src/builtins.rs` — built-in commands.
- `Programs/zlom/src/exec.rs` — pipelines, redirects, jobs, processes.
- `Programs/zlom/src/shell.rs` — shell and job state.
- `Programs/zlom/tests/integration.rs` — end-to-end binary tests.
- `Translations/` — code translators (library + `translate` CLI).

## License

MIT, see `LICENSE`.

## COLA — one backend, standalone program

The build backend is named COLA (works like the former OdRdza, but it
is one backend named cola; the legacy `OdRdza.rdza` descriptor is read
only for configuration compatibility). Descriptor: `Cola.rdza`.

    cola build|test|install|clean|deps|configure|check|package|rebuild [--dir DIR]
    cola build
    cola apk build|check|install|run   # APK via cargo-apk, see examples/cola-apk
    cola build --apk                   # APK shortcut
    cola chimera                   # Chimera CI pipeline from the chimera block
    cola maltego export [-o FILE]  # Maltego entities/transforms of the package graph

COLA stands in for cargo and make: cargo commands (build --release,
check, test, run, add, remove, update, search, publish --yes, init,
new, fmt, clippy, doc, bench, tree, metadata, login/logout, help
<COMMAND>) delegate to real cargo with identical arguments and exit
code; make commands (bare cola = default target, cola <TARGET>, -j N,
-C DIR, -f FILE, VAR=value) run via make or the Cola.rdza descriptor.
Priority: cargo flags go to cargo; without flags Cola.rdza wins over
Cargo.toml, Cargo.toml over Makefile. Put it in place of cargo with
alias cargo=cola or the Programs/rdza/scripts/cargo wrapper in PATH
(cola --install-alias). COLA does not reimplement cargo/rustc
internals — it delegates to them.

The `cola` program: Rust binary `src/bin/cola.rs` or the `scripts/cola`
wrapper. Foreign entrypoints auto-translate to Rust before building.
Rust core, Tor/HTTPS transport as in RDZA.

## SWAPSRV — module server

`Programs/swapsrv/` holds SWAPSRV 0.2.0, a bidirectional
module/library server in Rust (descriptor `Programs/SWAPSRV.arm21`).
Another program fetches a module or publishes its own over
127.0.0.1:7421: `swapsrv list|info|get|put`, publishing with token
and config consent, SHA-256 verification, no silent overwrite
(409/--force), audit log. `swapsrv` builtin in ZLOM, registry for
RDZA, publish/fetch actions for COLA, `swapsrv get --translate`
auto-translates foreign modules to Rust. Files output by rdza or
cola get the `.rdza` extension by default (opt out
`--keep-extension` / `RDZA_KEEP_EXTENSION=1`).
Details: `Programs/swapsrv/README.en.md`.

Autostart and index: the server starts itself when ecosystem
programs start (127.0.0.1:7421 health check, daemon under a
lock, disable with `SWAPSRV_AUTOSTART=0`/`swapsrv autostart
off`) and exposes a shareable program/module index
(`swapsrv index`, `GET /index`, `cx80 index`,
`zlom wrapper discover`). Docs: docs/zlom-ai-audyt.en.md.

Own-server audit: `swapsrv nikto [URL]` (headers, methods, version
disclosure, dangerous paths and traversal, upload without token,
TLS, recommendations) and `swapsrv burp` (proxy-audit of your own
traffic, tokens redacted in the log). A non-localhost target needs
`--i-own-this-server` and config consent. The module list requires
a token. Details: `Programs/swapsrv/README.en.md`,
`Programs/swapsrv/docs/audit.md`.

## Supported platforms

| Platform | Aliases | Rust triple | Status |
|---|---|---|---|
| android-arm | android arm | armv7-linux-androideabi | declared |
| android-arm64 | android aarch64 | aarch64-linux-android | declared |
| termux-arm | android termux (arm) | armv7-linux-androideabi | declared |
| termux-aarch64 | android termux | aarch64-linux-android | tested (Armani's phone, Moto G54) |
| linux-x86_64 | Linux amd64 | x86_64-unknown-linux-gnu | tested |
| linux-aarch64 | Linux arm64 | aarch64-unknown-linux-gnu | prepared (ARM64 release script, cross/native) |
| linux-i386 | i686 | i686-unknown-linux-gnu | declared |
| windows-x86_64 | win64 | x86_64-pc-windows-gnu | prepared (compile-only, ZLOM) |
| macos-aarch64 | macos-arm64 | aarch64-apple-darwin | prepared (compile-only, ZLOM) |
| macos-x86_64 | darwin | x86_64-apple-darwin | prepared (compile-only, ZLOM) |

Shared module: `Programs/common/platform.rs`, copied into each
program. `zlom --platform` shows the detected platform,
`cola build --target android-arm64` maps the name to a triple,
an RDZA package declares `platforms = [...]` in `rdza.rdza`,
a SWAPSRV module the `platform` field in `module.rdza`.

ARM64 release assets (`zlom-<version>-termux-aarch64.tar.gz`
built natively on the phone and
`zlom-<version>-linux-aarch64.tar.gz` cross from x86_64 or
natively, with SHA256 checksums and install.sh):
`scripts/build-arm64-release.sh`, described in
[docs/arm64-release.en.md](docs/arm64-release.en.md).


## Two cores: Rust and MOULD

Every application has a Rust core and, beside it, a MOULD core
(`src/mould_core.rs`): embedded MOULD parser/compiler, `mould`
shapes, capabilities, running `.mould`. Integration points:
ZLOM builtin `mould check|info|emit|run`, RDZA/COLA command
`rdza mould ...` and `language = "mould"` packages, SWAPSRV
command `swapsrv mould ...` (validating .mould modules before
publishing), Translations MOULD frontend/backend and 14
language-to-language programs with MOULD (56 total).

## Help and man pages

Every program has short `-h` / `--help` help (exit code 0):
`zlom`, `rdza`, `cola`, `swapsrv`, `translate`, `mouldc` and the
56 language2language programs (`py2rust`, `mould2py`, ...).
Man pages (section 1) for all 62 programs live in `man/*.1`,
generated by `scripts/gen-man.py`. Install:

```sh
scripts/install-man.sh        # ~/.local/share/man/man1, or $PREFIX/share/man/man1 in Termux
man zlom
man py2rust
```

Inside ZLOM there is also a `man <program>` builtin and `man --list`
(without installed pages it shows the built-in summary).
