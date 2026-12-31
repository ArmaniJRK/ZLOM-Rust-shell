# ZLOM — a shell in Rust

ZLOM 0.6.0-alpha.2 is a bash/sh-style shell written entirely in Rust,
zero external dependencies beyond this repository's own
`Translations` crate. Signals, process groups and termios go
through hand-written FFI; it builds offline (Linux, Termux).

Login shell: `zlom -l` / `zlom --login` (how Termux starts the
default session shell after `chsh`) and argv0 `-zlom` load
`~/.zlom_profile`, then `~/.zlomrc` and plugins (same trust
rules: own file only, no group/other write). `-i`/`--interactive`
forces interactive mode, `-li`/`-lic "command"` combinations work
like bash/sh, `zlom -c "command" [name [args]]` sets `$0`/`$1...`,
`--` ends options, a positional argument is a script. Termux
setup: build, copy the binary to `$PREFIX/bin/zlom`, check
`zlom -l -c 'echo works'`, then run `chsh` and pick `zlom`.
Recovery: a Termux failsafe session, or deleting
`~/.termux/shell`, restores the default bash.

Features: job control (Ctrl-C/Ctrl-Z, jobs/bg/fg), line editor
with history autosuggestions and syntax highlighting, prompt
themes (plain/color/minimal/atom), Ctrl-R, functions, loops, if/case, arrays and associative
arrays, coproc, extglob, command substitution and arithmetic,
heredocs, plugins in `~/.zlom/plugins`, config
`~/.zlom/config.rdza` in the .rdza format, TUI (`tui`:
history/files/jobs), PL/EN i18n, script sandbox, command audit,
destructive-command guard.

Plugin API 2.0: `plugin list|search|install|enable|disable|info|run`,
registry via SWAPSRV: `plugin search [query]` lists `plugin-<name>`
packages (kind rdza-package), `plugin install <name>[@version]`
downloads the bundle (manifest + base64 files) and installs with
the same validation as local installs (native_trust from the
registry is always cleared), `plugin publish <name>` publishes a
bundle; `--native-so` publishes just the .so, `plugin fetch`
downloads just the .so,
`plugin.rdza` manifests, dynamic loading without restart, Python
plugins (`zlom_plugin` shim), Rust/process plugins (JSON-RPC over
stdio) and native .so (dlopen, explicit `--trust-native`, no
isolation). Manifest permissions: fs_read/fs_write, network, exec,
env; per-plugin isolation `sandbox = "full|limits|off"` (full =
bubblewrap or a clear error). Details:
[docs/plugins.en.md](docs/plugins.en.md), examples in
`examples/plugins/`.

Auto-translation: a foreign-language file (`./script.py`, `.rb`,
`.js`, `.kt`, `.c`, `.cpp`, foreign shebang) is automatically
translated to Rust via Translations and run. Disable with
`ZLOM_NO_AUTOTRANSLATE=1`.

Transport: the `tor on|off|status` builtin sets a SOCKS5 proxy
for child commands. The `rdza`, `cola` and `swapsrv` builtins
find the bundled programs from `Programs/`.

Intelligent suggestions: Tab completes commands, arguments,
subcommands and flags of known tools (git, cargo, rdza, cola,
swapsrv, builtins), RDZA packages and history words; the ghost
suggestion uses history, else the single table candidate. A
command typo gets a correction hint ("did you mean `git`?").
Disable with `ZLOM_NO_SUGGEST=1` or `suggest = false`.
Candidates are also generated from the `man/*.1` pages
(commands, subcommands/nested subcommands from the synopsis,
flags from the synopsis and OPTIONS; directories as for the
`man` builtin: `$ZLOM_MAN_DIR`, `./man`, relative to the binary,
`~/.local/share/man/man1`, `$PREFIX/share/man/man1`; cache
refreshed when a page changes, `.1.gz` files skipped) and merged
with the hand-written tables, which remain the fallback when no
man pages exist.

History in `~/.zlom_history` (0600, `ZLOM_HISTSIZE` cap) is
shared across mux panes/sessions and separate shells: writes
and trimming under an `flock` lock on `~/.zlom_history.lock`,
consecutive identical commands deduplicated (also across
panes), and a sync before each prompt picks up entries from
other panes without a restart and does not undo `history -c`.

Atom theme: `ZLOM_THEME=atom` or `theme = "atom"` in the config
enables an Atom One Dark style colorful interface — prompt,
syntax highlighting, suggestion ghost, mux status bar and TUI
tabs. Truecolor with `COLORTERM=truecolor`, otherwise a
256-color approximation; `NO_COLOR`/`ZLOM_NO_COLOR` disables
colors.

Multiplexer: `zlom mux new <name> [dir] [-d] [--restore]`,
`mux attach <name> [--guest] [--token T]`, `mux list`,
`mux windows|clients <name>`, `mux share <name> [--rw]`,
`mux unshare`, `mux save-layout|layout <name>`, `mux clipboard`,
`mux new-window <name>`, `mux kill` — many independent project
sessions, many clients per session, daemon survives the client
app closing, pane layout autosave and restore. Sharing to
another user by token: read-only guest, owner by socket UID.
Windows and PTY panes, per-cell SGR colors, scrollback (1000
lines, `ZLOM_MUX_SCROLLBACK`), Ctrl-B [ copy mode (k/j/h/l,
v select, y copy via OSC 52, PgUp/PgDn, g/G, q), Ctrl-B ]
paste, SGR 1006 mouse and touch (click focus, wheel scroll,
drag selects, dragging a border resizes the pane, clicking a
window on the status bar selects it, double-click a pane zooms,
vertical swipe pages),
alternate screen for full-screen programs, wide Unicode chars.
Prefix Ctrl-B: %/" split, o next pane, x close, c new window,
n/p, 0-9, , rename, & close window, </> move window, d detach.
Limits: combining marks skipped, restore does not bring back
processes or scrollback, size follows the smallest owner client.

Mouse and touch: SGR 1006 reports (modes 1000/1002/1006); in
Termux a tap is a click, a finger drag is a drag, a fast move is
a swipe, and pinch-zoom is handled by Termux itself (font size),
never sent to the app. Line editor: click places the cursor
(also in wrapped lines), drag selects text and copies it via
OSC 52, double-click/long-press selects a word, wheel and
up/down swipe walk history, left/right swipe moves by word,
right click accepts the suggestion. TUI: clickable tabs and
rows (double-click = Enter), wheel, swipe switches view/page,
right click = Esc. `ZLOM_MOUSE=0` disables it and restores
terminal selection (long-press in Termux).

Platforms: tested on Linux x86_64 and Termux aarch64 (Moto G54);
declared android-arm/arm64, termux-arm, linux-i386; prepared
(compile-only, `cargo check --target x86_64-pc-windows-gnu`;
not tested on Windows hardware) Windows x86_64 and macOS
aarch64/x86_64. On Windows, mux (no ConPTY+named pipes), TUI
(no Console/VT raw mode) and sandbox `limits`/`full` (no Job
Objects/AppContainer) end with a clear error 126 — never a
silent downgrade; explicit `--sandbox=off` works. REPL/`-c`/
scripts/PATH+PATHEXT commands are intended to work. Abstraction layer:
`src/os.rs`; matrix and details: [docs/platforms.en.md](docs/platforms.en.md).
`zlom --platform` shows the platform and capabilities.

Build and test:

    cargo test
    cargo build --release
    ./target/release/zlom

Details and limits: the repository root README. Polish:
[README.md](README.md).

Security: the script sandbox has three user-chosen modes —
`zlom --sandbox=full|limits|off script` (default also settable
in config: `sandbox { mode = "limits" }`, precedence CLI >
`ZLOM_SANDBOX_MODE` > config). `full` = namespaces
(user/mount/pid/net) + chroot + seccomp, Linux x86_64/aarch64
only, only the script file visible, no network; unavailable
`full` (e.g. Termux/Android) is a clear error and the script
does not run — never a silent downgrade to `limits`. `limits` =
timeout, resource limits and optional clean env, no file/network
isolation. `off` = explicit no sandbox. The destructive-command
guard is a seatbelt, not a sandbox: programs run from the shell
act with the user's privileges and the shell does not isolate
them. Boundary table: [../../SECURITY.en.md](../../SECURITY.en.md).
Details: [docs/audit.md](docs/audit.md).

Tools:

- ZLOM Doctor: `doctor [--json] [--fix]` — diagnostics of the
  whole RDZA environment: rdza/cola/swapsrv/translate presence
  and versions, configs, platform, tor, PATH, permissions, disk,
  fix suggestions; `--fix` creates work directories and repairs
  config chmod. Also `zlom doctor`.
- ZLOM Watch: `watch <path...> --exec COMMAND [-r]
  [--debounce MS] [--polling]` — file/event monitoring (inotify,
  polling fallback), the command gets $ZLOM_WATCH_PATH. Also
  `zlom watch`.
- ZLOM Session: `session list|save|restore|show|delete|mux
  <name>` — terminal sessions: cwd, env (no secrets), aliases and
  history in `~/.zlom/sessions/<name>.rdza`, mux integration.
  Also `zlom session`.
- ZLOM Backup: `backup create [name] [--keep N]|list|show|verify|
  restore <name> [--force]|delete <name>` — snapshots of sessions
  and configuration (`~/.zlomrc`, `~/.zlom/config.rdza`,
  `~/.zlom/sessions/*.rdza`, `~/.zlom/plugins/`) in
  `~/.zlom/backups/<name>/` with a SHA-256 manifest; restore
  verifies checksums first and without `--force` never overwrites
  differing files. Out of scope: history, audit logs, mux sockets,
  other programs' configs. Snapshots are not encrypted (0700/0600).
  Also `zlom backup`.
- ZLOM Sysmon: `sysmon [--json] [--top] [--cpu-max PCT]
  [--mem-max PCT] [--disk-max PCT]` — system monitoring from
  /proc: CPU, RAM, disk, network, processes; threshold breach
  prints ALERT and exits 2. Also `zlom sysmon`.
- Automation (`cron`/`queue`/`notify`, also `zlom cron|queue|notify`):
  cyclic jobs via `cron add --every 5m|--schedule "0 9 * * mon-fri"`
  (5 crontab-style fields: lists/ranges/steps, weekday and month
  names, `@daily`-style aliases; local time, missed runs coalesce
  into one) with a command after `--` or your own `--script FILE`,
  `cron list|show|run|enable|disable|remove`, `cron run-due`, and
  the `cron daemon [--detach|--stop]` scheduler (log
  `~/.zlom/cron.log`). Task queue: `queue add [--priority N]
  [--retries N] [--retry-delay S] [--delay S] -- COMMAND`,
  `queue list|show|cancel|retry|remove|clear`, sequential
  `queue run [--once|--max N]` and `queue worker [--detach|--stop]`;
  statuses pending/running/done/failed/cancelled. State lives in
  `~/.zlom/cron.rdza` and `~/.zlom/queue.rdza` (.rdza format, 0600
  in a 0700 directory; symlinks rejected, other-owned or
  group/other-writable state files and scripts rejected). Jobs run
  without stdin, with a sanitized PATH and the strict guard
  (`--unsafe` disables it), optionally `--timeout S` (exit 124)
  and `--sandbox limits` (plus `full` for `--script`; unavailable
  means a clear error, never a silent downgrade). Adding a job
  starts nothing in the background — the daemon/worker is opt-in.
- Error notifications: `notify on|off|status|send|test|log`,
  `notify run -- COMMAND`, and `watch --notify-on-error`. Off by
  default (opt-in; `ZLOM_NOTIFY=1/0` overrides). A failed cron or
  queue job appends to `~/.zlom/notifications.log` (0600), rings
  the terminal bell, and shows a desktop notification via a
  trusted `notify-send` or `termux-notification` when available;
  `--no-notify` on a job disables it for that job.
