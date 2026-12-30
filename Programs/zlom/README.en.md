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

Plugin API 2.0: `plugin list|install|enable|disable|info|run`,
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
`mux list`, `mux kill` — project sessions with PTY panes, daemon
and socket in `~/.zlom/mux/`, detach/reattach without losing
processes. Prefix Ctrl-B: % vertical split, " horizontal,
o next pane, c new, x close, d detach. Limits vs tmux: minimal
terminal emulator (no SGR colors or alternate screen), one
client per session, no windows or scrollback.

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
- ZLOM Sysmon: `sysmon [--json] [--top] [--cpu-max PCT]
  [--mem-max PCT] [--disk-max PCT]` — system monitoring from
  /proc: CPU, RAM, disk, network, processes; threshold breach
  prints ALERT and exits 2. Also `zlom sysmon`.
