# ZLOM — a shell in Rust

ZLOM 0.5.1 is a bash/sh-style shell written entirely in Rust,
zero external dependencies beyond this repository's own
`Translations` crate. Signals, process groups and termios go
through hand-written FFI; it builds offline (Linux, Termux).

Features: job control (Ctrl-C/Ctrl-Z, jobs/bg/fg), line editor
with history autosuggestions and syntax highlighting, prompt
themes, Ctrl-R, functions, loops, if/case, arrays and associative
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

Multiplexer: `zlom mux new <name> [dir]`, `mux attach`,
`mux list`, `mux windows <name>`, `mux kill` — project sessions
with windows and PTY panes, daemon and socket in `~/.zlom/mux/`,
detach/reattach without losing processes. SGR colors (fg/bg
16/256/RGB, bold/dim/italic/underline/reverse) are kept per cell
and replayed in each frame. Pane scrollback (1000 lines by
default, `ZLOM_MUX_SCROLLBACK`, 0 disables): Ctrl-B [ copy mode
(k/j, arrows, PgUp/PgDn, g/G, q exits). Prefix Ctrl-B: % vertical
split, " horizontal, o next pane, x close pane, c new window,
n/p next/previous window, 0-9 select window, , rename window,
& close window, l last window, d detach. Limits vs tmux: minimal
emulator (no alternate screen, so full-screen programs draw in
the main buffer; wide chars count as 1; no mouse or selection
copy to clipboard — copy mode only scrolls), one client per
session, no automatic window names or window moving/joining.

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
guard is a seatbelt, not a sandbox. Details:
[docs/audit.md](docs/audit.md).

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
