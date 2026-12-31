# Changelog

## Unreleased

- Cleanup after review (documentation): security boundaries
  stated plainly in SECURITY.md/.en.md (the guard is a brake,
  not a sandbox; limits without system isolation; programs run
  from the shell act with the user's privileges), INSPEKCJA.md
  refreshed on current code with full tests of every program,
  new docs/architektura.md/.en.md with module boundaries,
  dependencies clarified per program in README and
  DEPENDENCIES.md/.en.md (shell independence ≠ platform's),
  README versions matching the manifests.

- ZLOM 0.6.0-alpha.2: critical login-shell fix — `zlom -l`/
  `--login`, `-i`, `-lic` combinations, argv0 `-zlom` like
  bash/sh (Termux starts the default session shell with `-l`;
  before this every session died on `unknown option: -l`).
  Login loads `~/.zlom_profile`, then `~/.zlomrc`.

- ZLOM-CLOVER 0.1.0: new program, demo slot 5x3 in the terminal
  (25 lines, WILD/WILD x2, clovers +3 free spins, HOLD AND WIN
  with balls/respins/demo jackpots), virtual credits only with
  a DEMO MODE label. ANSI TUI, spin/sim (offline RTP around
  85%)/paytable/rules/stats/reset, MOULD core, wrapper, SWAPSRV
  index, zlom-ai knowledge and suggestions.

- ZLOM-AI 0.2.2: meth as the 5th security module of the
  auditing app (`test meth [path]`, alias `meth`) — ELF/PE/APK
  binary metadata offline, section entropy, .symtab,
  PIE/NX/RELRO hardening, imports, SHA-256 change; prefers
  `rdza meth analyze --json`, otherwise a built-in parser.
  No payload signatures. audit security = 5 modules,
  audit all = 17, SWAPSRV index 19 programs, meth-smoke
  test app.

- CX80 0.3.0: three new cores, Go, Java and PHP, just like the
  rest (src/cores/{go,java,php}.rs: rules, detection,
  parse/emit/check, 42 snippet) — 11 cores in total, the x11
  language, the CX80 name stays (Forge 0.3.0 builds 9 languages,
  CX80 0.3.0 mixes 11 in one program). Mixing and @go/@java/@php
  sections, complete-program emit (package main / class Main /
  <?php) via dedicated generators, engine test with 110
  directions, guardian patterns for Go/Java/PHP, init with 11
  modules. Translations and the 56 language2language scripts
  unchanged; execution still through Rust.

- Small security/audit package: zlom-ai 0.2.1 as the auditing
  app (audit all/security/modules, trend, history, periodic
  schedule off by default: ZLOM cron/systemd/daemon) + SWAPSRV
  0.2.0 with autostart on ecosystem program start and a
  program/module index (GET /index, swapsrv index, cx80 index,
  zlom wrapper discover via the index). Docs:
  docs/zlom-ai-audyt.en.md.

- ZLOM-AI 0.2.1: security modules in the testing app —
  ClamAV (offline scan, explicit quarantine), auditd (Linux
  Audit read-only, ZLOM rules), Wazuh (local files/alerts
  without API, XML rules) and OpenDKIM (offline DKIM
  config/header, DNS only with --dns; assumption
  "OpenDKM" = OpenDKIM). Test apps clamav-smoke/audit-smoke/
  wazuh-smoke/opendkim-smoke; SKIP without tools is not a
  test-all failure.

- CX80 0.2.0 as an engine with 8 language cores
  (src/cores/{rust,mould,python,kotlin,node,c,cpp,ruby}.rs:
  syntax rules, detection, parse/emit/check, 42 snippet),
  Engine embedding API (pipeline, hooks, translate
  core->IR->core), cores/core/engine/engine test commands,
  examples/engine.rs, docs/cx80-silnik.en.md. Cores are
  frontends/backends over the IR, not native VMs.
  Language2language scripts and translate unchanged.

- ZLOM-AI 0.2.0: offline tests of ecosystem modules and
  projects (test modules/run/all/report, cola or cargo
  --offline), test apps (buggy-rust, mould-ok, cx80-mix,
  translations-smoke) in a work copy, rule-based code fixer
  (dry-run by default, --apply with backup, test fix loop)
  and offline self-learning: episodes and rule weights, BM25
  repo index, learn teach/forget/unknown/good/bad/stats/
  export/import (not model training, never bypasses consent).
  Docs: docs/zlom-ai-testy.en.md, wrapper testing/fixing/
  learning.

- CX80 — the x8 language: gets everything, writes everything.
  New program Programs/cx80: syntax mixed between 8 languages
  (rust, mould, python, kotlin, node, c, cpp, ruby) in one
  program and one namespace, Cx80.rdza package / .cx80 file,
  zlom-ai guardian (check/guard, capabilities, --require-ai,
  --watch), build/run of one binary program, emit to every
  language, syntax map, pack/unpack/verify .cx80.rdza. cx80
  wrapper, man page, docs/cx80.en.md, zlom-ai knowledge topic.
  Translations language2language scripts and translate unchanged.

- New programs: zlom-edit, zlom-proc, zlom-db, zlom-dev,
  zlom-ai, zlom-usb (Rust+MOULD cores, -h, man, PL+EN);
  ZLOM automation cron/queue/notify; autonomous wrapper
  modules via SWAPSRV (docs/wrappers.en.md).

- COLA disk images: `cola img build` FAT16/FAT32 natively in
  Rust (VFAT) and ext4 via mke2fs, MBR table, `--bootable` with
  a bootloader or stub; `cola iso build` ISO9660+Joliet natively,
  El Torito BIOS/UEFI; `cola img|iso verify|info` with structure
  and SHA-256 (.sha256 file); `rdza install` installs .img/.iso
  contents. Docs: cola-images.md (+EN).

- Hardening of all applications + Windows polish: ZLOM relative
  PATH/mux guest/plugins/flash confirm/sandbox fds/session env;
  RDZA/COLA native-builder sandbox, build.rs directives, module
  and SWAPSRV-dep SHA-256, crates.io caps, chimera/autopsy/
  maltego tests and escaping; SWAPSRV module ownership,
  module+version+body signature, smuggling, rate limits; MOULD
  capability bypasses closed; Translations Mould-emit validation.
  Windows: cargo check x86_64-pc-windows-gnu everywhere, clear
  mux/TUI/sandbox degradation. SECURITY.md (+EN) updated.

- Android tools in ZLOM and COLA: `android`/`flash`/`serial`
  builtins and `cola android|flash|serial|usb` (adb/fastboot,
  heimdall, usb_modeswitch, putty/plink, picocom), device
  detection, own-device flashing with `--confirm <serial>`,
  `--dry-run` with image SHA-256, partition allowlist,
  unlock/FRP/erase rejected; `cola apk install|run` via adb.
  RDZA packages: repo/android-tools-index.json and source
  descriptors Programs/rdza/packages/{heimdall,usb-modeswitch,putty}.
  Docs: docs/android-tools.en.md.

- ZLOM mouse and touch: SGR 1006 in the editor (click cursor,
  selection + OSC 52 copy, wheel/swipe history), TUI (clickable
  tabs/rows) and mux (border drag resizes panes, window click,
  double-click zoom, swipe paging); tap/double/long/swipe
  gestures from Termux touch, pinch stays with Termux,
  `ZLOM_MOUSE=0` disables.

- COLA without cargo: `cola test` like cargo (lib and every bin,
  integration, doctests, examples, selectors/filter/--no-fail-fast,
  CARGO_BIN_EXE_*), src/bin autodiscovery (Translations 57 bins),
  --all-features/--no-default-features and optional deps,
  Cargo.toml-only projects built natively, rust-toolchain.toml
  without the rustup shim, rustc version in the fingerprint
  (no more E0786), registry artifact cache, root workspace
  (cola test at the root = all projects).

- Bug-hunt fixes + small features: `zlom doctor --fix` creates
  missing configs (0600, never overwriting), directories and
  history, fixes permissions and removes stale mux sockets;
  ALL_PROXY passwords redacted in doctor/tor. ZLOM parser:
  dangling &&/|| and syntax errors are rc=2, editor full
  CSI/bracketed paste, dynamic variables
  ($RANDOM/$SECONDS/$UID...), ~user, wrapping arithmetic like
  bash. `cola watch` rebuilds on file changes. RDZA installs
  .deb/.tar packages from the Termux index (local E2E test, no
  network), resolver diamonds/provides/conflicts fixed.
  `mouldc repl` interactive and piped. Translators: stdin
  pipe, `-o -` to stdout, `translate --run` from stdin;
  duplicate definitions and out-of-i64 literals are errors.
  SWAPSRV: .rdza depth limit (no more stack overflow),
  duplicate keys, HTTP header sanitization. Clippy: 0
  warnings everywhere.

- Shared mux history + man-page completions: `~/.zlom_history` is
  shared by mux panes/sessions and separate shells — writes and
  trimming under an `flock` lock (`~/.zlom_history.lock`, also
  covering the trim rename), consecutive identical commands
  deduplicated across panes, and a sync before each prompt picks
  up other panes' entries without a restart and does not undo
  `history -c` (`history_file::SharedHistory`). Tab completion
  and the ghost suggestion generate candidates from the
  `man/*.1` pages (commands, subcommands/nested subcommands from
  the synopsis, flags from the synopsis and OPTIONS; directories
  as for the `man` builtin, cache refreshed when a page changes)
  merged with the hand-written `suggest.rs` tables as fallback.

- ARM64 release assets: scripts/build-arm64-release.sh builds
  zlom-<version>-termux-aarch64.tar.gz natively on the phone
  (Termux) and zlom-<version>-linux-aarch64.tar.gz cross from
  x86_64 or natively on aarch64 (core zlom/rdza/cola/swapsrv/
  mouldc/translate, man pages, an install.sh that refuses a
  mismatched asset, BUILD-INFO, .sha256 + SHA256SUMS.txt
  checksums; --with-translations-pairs adds the 56
  language2language programs). CI: linux-aarch64 in the
  testy-platformy matrix plus build-arm64-linux (cross,
  artifacts) and build-arm64-termux (self-hosted Termux
  runner, manual) jobs; the workflow is still when: never.
  Docs PL+EN: docs/arm64-release.en.md. A real cross-build
  and an on-phone build have not been run yet (no cross
  toolchain on the build machine; verified with bash -n,
  --help, --dry-run and a cargo-stub packaging test).
- ZLOM: more precise parsing and bash conformance. `trap` for
  every catchable signal plus EXIT/ERR (names, SIG prefix, numbers;
  `trap ''` ignores, `trap -` removes, `trap -p/-l`), bash-style
  trap reset in subshells (ignored signals stay ignored, `kill $$`
  from a subshell reaches the parent, `kill $BASHPID` only the
  subshell), `wait` interrupted by a trap (exit code 128+signal).
  Syntax errors carry line and column (tokens carry positions,
  source segments know their origin). File descriptors:
  `exec {fd}>file` (allocates fd >= 10), `exec {fd}>&-`, fixed
  `exec N<file` / `read -u N` / `<&N` (a file landing on the target
  fd was being closed), dup from a closed fd is an error, fd > 255.
  Plus `PIPESTATUS`, `$BASHPID`, silent oversized `shift` (code 1,
  no message), `[1] pid` job notices only when interactive,
  bash-style `printf %q`, and a bash conformance corpus
  (tests/conformance.rs, 48 scripts: stdout + exit code under both
  shells).

- Help and man: `-h`/`--help` in every program (zlom, rdza,
  cola, swapsrv, translate, mouldc, 56 language2language
  programs), 62 man pages in man/*.1 (scripts/gen-man.py),
  scripts/install-man.sh installer, `man` builtin in ZLOM.

- MOULD 0.1.1: square brackets instead of parentheses (fn main[],
  print[x]), mouldc fmt and mouldc suggest (ZLOM-style suggestions,
  mouldc/MOULD word tables in ZLOM suggest), clean
  permissions = fs_read, parser hardening and fuzz tests.

- MOULD 0.1.0: new programming language (Programs/mould, .mould
  files, mouldc to Rust via Translations IR), mould shapes checked
  at compile time, in-code capabilities, .rdza manifest in source,
  COLA/RDZA/ZLOM integration.

- COLA native: SWAPSRV dependencies with semver requirements
  (`swapsrv:name@^1.2`, `~`, ranges, `1.x`, `latest`; bare x.y.z
  still exact), resolved from `GET /module/<name>`, `--offline`
  from cache; basic workspaces (`workspace { members }`, dependency
  order, `-p`/`--workspace`/`--exclude`, `workspace:name@req`);
  `cola doctor` (toolchain/targets/manifest/SWAPSRV); `cola doc`
  with deps, crate version, index and `--document-private-items`/
  `--open`/`--no-deps`. `rdza release sign|verify|check`: release
  signing (Ed25519 PEM / HMAC, metadata payload) and
  stable/beta/nightly update channels (docs/release.en.md).

- ZLOM 0.5.1: Plugin API 2.0 hardening (host.fs/host.exec),
  regression tests, CI ready to enable when minutes return.
- Security audit of all programs (SECURITY.en.md, docs/audit.md
  per program) and user-chosen sandbox --sandbox=full|limits|off
  in ZLOM and RDZA/COLA, never a silent isolation downgrade.
- ZLOM Unreleased: smart suggestions (command, argument and flag
  completion, history, typos) and mux multiplexer (sessions/
  projects, PTY panes, detach/reattach, Ctrl-B prefix).
- Translations 0.3.0: richer IR (lists, dictionaries, methods,
  try/except), type analysis, errors with column, execution-result
  conformance tests, compatibility matrix.
- SWAPSRV: nikto audit and burp proxy-audit of your own server,
  security headers, audit hardening (constant-time token, limits,
  HMAC). The module list requires a token.
- RDZA 0.7.0: autopsy and meth (ELF/PE/APK metadata analysis),
  COLA in place of cargo/make, APK building, Chimera and Maltego.
- Branches: main contains the Backend-cola merge (RDZA/COLA/
  SWAPSRV), further work on main; .rdza extension by default for
  rdza/cola artifacts, opt out with --keep-extension.


- SWAPSRV 0.1.0 (Programs/swapsrv): bidirectional module server,
  publishing with token and consent, SHA-256, 409/--force, audit
  log, swapsrv builtin in ZLOM, RDZA/COLA/Translations
  integration, .rdza extension by default for rdza/cola artifacts.

- COLA in place of cargo and make: same commands as cargo
  (delegated to real cargo, publish --yes) and make (default
  target, -j, -C, -f, VAR=value), APK cola apk run and
  cola build --apk, scripts/cargo wrapper.

- COLA as the separate `cola <action>` program, no cola subcommand in rdza.

- RDZA 0.7.0: the build backend is named COLA (one backend, works
  like the former OdRdza; legacy OdRdza.rdza read only for
  configuration compatibility), cola program (Rust binary + wrapper),
  Cola.rdza descriptor, cola apk via cargo-apk, Chimera CI module,
  Maltego export module, auto-translation before build.


- Architecture (2026-12-30): Rust core everywhere, the Rust core
  automatically translates Python/Kotlin/Node/C/C++/Ruby to Rust
  on language conflict (ZLOM execution, RDZA install), Tor/HTTPS
  transport. RDZA 0.6.0: tor=auto, socks5 config key, RDZA_TOR,
  --tor/--no-tor, .onion always via Tor, tor_required fail-closed.
  ZLOM 0.5.0: tor on|off|status builtin.

- Programs/rdza 0.4.0: apt/pkg-style package handling (update/upgrade,
  purge, autoremove, depends/rdepends, policy, hold/pin, sbom,
  completions), archive installs .deb/.tar.*/.zip/.7z/.rar/.rpm/.apk/
  .AppImage and rdza pack.

- Programs/rdza: RDZA 0.3.0 package manager entirely in
  Rust, automatically translating foreign-language packages to
  Rust via Translations on install; the rdza builtin in ZLOM
  finds the bundled binary.

## 0.4.0 — 2026-12-30

Modules from RDZA compiled into the shell: .rdza format, TUI, i18n.

- Configuration ~/.zlom/config.rdza (.rdza format from RDZA):
  theme, PS1 prompt, history size, suggestions, highlighting,
  aliases, env, plugins; ownership check like .zlomrc,
  environment overrides the file. config / config init /
  config edit / config path builtin.
- PL/EN i18n from RDZA: ZLOM_LANG, then LANG, Polish by
  default; command errors, guard, jobs, help, CLI, config/TUI.
- tui: full-screen history/files/jobs browser (RDZA TUI adapted
  without crossterm, ANSI + own FFI).

## 0.3.0 — 2026-12-30

All improvements at once: interactivity, language, integrations,
security and reliability.

- Fish-style history suggestions, syntax highlighting, prompt
  themes with right prompt (time, git branch), Ctrl-R search.
- Associative arrays, nameref, extglob, coproc, read -s/-t,
  alias after operators, BASH_REMATCH groups (own regex engine),
  rdza builtin, foreign shebang without extension.
- Plugins from ~/.zlom/plugins with ownership checks.
- Script sandbox: resource limits, timeout, clean environment.
- Opt-in ZLOM_AUDIT log, parser fuzz tests, benchmarks.

## Unreleased

- `Translations/`: 42 language-to-language programs (`py2rust`,
  `rust2py`, `kotlin2rust`, `node2rust`, `c2rust`, `ruby2rust` and
  every other pair of the 7 languages, every direction), shared CLI
  in `src/cli.rs`, `--run` for rust/python/node/ruby/c/cpp targets
  (kotlin: clear error), installer `Translations/scripts/install.sh`,
  `translations` crate 0.2.0.
- ZLOM: auto-translation on language conflict — `./script.py`,
  `script.py`, `zlom script.py` and `source script.py` automatically
  invoke the `py2rust --run` equivalent (a shebang for its own
  interpreter in PATH runs natively; disable with
  `ZLOM_NO_AUTOTRANSLATE=1`; hint when a missing command matches a
  foreign-language file).

## 0.2.0 — 2026-12-30

Full shell language, job control, line editor, persistent history,
Translations integration and a security layer. Zero external
dependencies (own FFI instead of the libc crate; the only exception
is this repo's own `translations` crate — building zlom requires
the `Translations/` directory).

- Language: functions (local/return/recursion), for/while/until/
  select, if/case, $(...), <(...), $((...)), ((...)), arrays,
  positional parameters, heredoc, [[ ... ]], printf, read,
  set -e/-u/-x/pipefail, multi-line constructs with PS2, glob in
  every path component plus **, same-line alias after `;`,
  built-in kill (kill(2), no /bin/kill).
- Job control: the interactive shell ignores SIGINT/SIGTSTP/
  SIGTTIN/SIGTTOU, children get default dispositions and their own
  process groups (setpgid), the terminal goes to the foreground
  job (tcsetpgrp), Ctrl-Z stops a job, jobs shows
  Running/Stopped/Done, bg/fg with SIGCONT, notifications
  before the prompt.
- REPL line editor (own, raw mode via termios FFI, no rustyline):
  arrows, history, Ctrl-A/E/K/U/W/L, Home/End/Delete, Tab
  completion (commands/PATH/paths/$variables, second Tab lists),
  Ctrl-C cancels the line, Ctrl-D exits. Pipe behaviour unchanged.
- Persistent history ~/.zlom_history: loaded at startup, appended
  per command, 0600, ZLOM_HISTSIZE cap (1000).
- New `Translations/` directory: bidirectional code translators
  between Rust, Python, Kotlin, JavaScript (Node.js), C, C++ and
  Ruby (IR, `translate(source, from, to)` API, `translate` CLI)
  plus the shell `translate` builtin, including
  `translate --run file.py`: translate to Rust, compile with rustc
  in a private 0700 temp dir, run with arguments and exit code.
- Security: destructive-command guard (rm -rf /, ~, /*, mkfs*,
  dd of=/dev/..., fork bomb, chmod -R 777 /, > /dev/sdX) — asks
  interactively, warns in scripts, ZLOM_STRICT=1 refuses,
  ZLOM_UNSAFE=1/--unsafe disables; ~/.zlomrc only if owned by you
  and not group/world-writable; warning on `.`/empty PATH entry
  and lookup never silently from the current directory; temp
  files O_EXCL 0600. The guard is a seatbelt, not a sandbox.
- trap EXIT/INT.
- 45 unit and 43 integration tests (zlom) plus Translations tests.
  GitLab CI still disabled (no compute minutes).

Known limits: no associative arrays, coprocesses or extglob;
BASH_REMATCH whole match only; trap EXIT/INT only; read -s
without disabling echo, read -t without timeout; aliases do not
expand after &&/||/|; Ctrl-Z does not stop a foreground compound
construct/builtin.

## 0.1.0 — 2026-12-30

First working ZLOM: a bash/sh-like shell written entirely in Rust,
zero external dependencies, code in `Programs/`.

- Modes: interactive REPL (prompt with cwd and non-zero status,
  `~/.zlomrc` at startup), `-c`, script file, `--help`, `--version`.
- Parser: quotes, escapes, comments, `$VAR`/`${VAR}`/`$?`/`$$`,
  tilde, word splitting, glob `* ? [...]`, assignments.
- Operators: `|`, `>`, `>>`, `<`, `2>`, `2>>`, `;`, `&&`, `||`, `&`.
- Builtins: cd, pwd, echo, export, unset, env, set, exit, help,
  history (`!!`, `!n`), alias/unalias, source/., true, false,
  test/[, which, type, jobs, fg, wait, kill.
- External commands via PATH, status 127/126 for not found /
  permission denied, builtins work in pipelines and redirects.
- 14 unit tests and 12 integration tests.
- GitLab CI replaced with a single disabled test job
  (no compute minutes; SAST template removed).

Known limits: no job control / SIGINT handling, no completion,
no functions, loops, if, command substitution, or arithmetic.
- Platforms: android-arm, android-arm64/aarch64, termux-arm/aarch64, linux-x86_64/amd64, linux-i386; shared platform module, zlom --platform, cola --target, rdza platforms, swapsrv platform, CI matrix.
