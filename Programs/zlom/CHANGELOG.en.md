# CHANGELOG — ZLOM

## Unreleased

- Mux multiplexer: per-cell SGR colors (fg/bg 16/256/RGB,
  bold/dim/italic/underline/reverse, 38:5:n form too), pane
  scrollback (1000 lines by default, ZLOM_MUX_SCROLLBACK) with
  Ctrl-B [ copy mode (k/j, arrows, PgUp/PgDn, g/G, q), tmux-like
  windows (Ctrl-B c/n/p/0-9/,/&/l, window list in the status bar,
  `mux windows <session>`). Note: Ctrl-B c now creates a window
  (previously a pane; splits are still %/"). Limits: no alternate
  screen, mouse, or selection copy to clipboard.
- ZLOM Backup: `backup create [name] [--keep N]|list|show|verify|
  restore <name> [--force]|delete` (builtin and `zlom backup`) —
  snapshots of ~/.zlomrc, ~/.zlom/config.rdza,
  ~/.zlom/sessions/*.rdza and ~/.zlom/plugins/ in
  ~/.zlom/backups/<name>/ (0700/0600) with a SHA-256 manifest;
  restore verifies checksums before writing, without --force it
  overwrites neither differing files nor symlinks, --keep prunes
  old snapshots. No encryption; history, audit logs and mux
  sockets are out of scope.
- Plugin registry via SWAPSRV: `plugin search [query]`,
  `plugin install <name>[@version]` (rdza-package bundle
  plugin-<name>: manifest + base64 files, same validation as a
  local install, native_trust from the registry cleared, SHA-256
  verified by the swapsrv client), `plugin publish <name>
  [--version V] [--force]` publishes a bundle; the previous
  .so-only flow is under `plugin publish --native-so` and
  `plugin fetch`. The SWAPSRV metadata signature is not verified
  cryptographically.

## 0.5.1 — 2026-12-30

- Plugin API 2.0 security: host.fs.read/write on canonical paths
  with O_NOFOLLOW, atomic 0600 writes, 1 MiB caps, absolute/~/
  permission prefixes rejecting overly broad ones (/, ~);
  host.exec with exec_allow allowlist, argv validation, clean
  environment, plugin-dir cwd, process group killed on timeout
  and parallel stdout/stderr draining capped at 256 KiB (no
  large-output deadlock); host.log sanitized. Regression tests:
  permission bypass, symlinks, timeouts, large output, clean env.

- ZLOM Doctor/Watch/Session/Sysmon tools: `doctor` builtin
  (RDZA environment diagnostics, --json/--fix), `watch`
  (inotify/polling, --exec, debounce), `session` (save/restore
  cwd/env/history, mux integration), `sysmon` (/proc monitoring,
  --json/--top, ALERT thresholds); also `zlom doctor` CLI modes.
  Subcommand and flag suggestions.

- Plugin API 2.0: dynamic extension loading without restart,
  `plugin.rdza` manifests, API versioning (host 2.x), Python plugins
  (`zlom_plugin` shim), Rust/process plugins (JSON-RPC over stdio),
  native .so via dlopen with explicit trust, fs_read/fs_write/
  network/exec/env permissions enforced by the host API, per-plugin
  sandbox full (bubblewrap)/limits/off isolation, timeout, commands
  `plugin list|install|enable|disable|info|run` and plugin-declared
  commands. Docs: docs/plugins.en.md.

- Security audit (docs/audit.md): script sandbox
  `--sandbox=full|limits|off` + config `sandbox { mode, timeout,
  clean_env }` (full = namespaces/chroot/seccomp or a clear error
  with no downgrade to limits; Termux/Android: full unavailable),
  harder guard (sudo/env/exec/xargs wrappers, path normalization),
  startup-file trust (owner, permissions, parent directory, 1 MiB
  cap), history/audit without symlinks at 0600, parser/glob depth
  limits, FFI fixes (termios alignment, EINTR, Android errno).

- Intelligent suggestions: command and argument completion,
  subcommands and flags of known tools, RDZA packages, history
  words, command typo recognition.
- Built-in multiplexer `zlom mux`: project sessions, PTY panes
  (horizontal/vertical split, Ctrl-B prefix), daemon and socket
  in `~/.zlom/mux/`, detach/reattach.

## 0.5.0 — 2026-12-30

- `tor on|off|status` builtin: SOCKS5 proxy for child commands,
  Tor/HTTPS transport.
- `rdza` and `swapsrv` builtins find the bundled programs.
- Auto-translation of foreign shebangs and files to Rust.

## 0.4.0 — 2026-12-30

- .rdza format and `~/.zlom/config.rdza` config, TUI, PL/EN i18n.

## 0.3.0 — 2026-12-30

- History autosuggestions, syntax highlighting, prompt themes,
  Ctrl-R, associative arrays, coproc, extglob, plugins, sandbox,
  audit, fuzz tests, benchmarks.

## 0.2.0 — 2026-12-30

- Job control, line editor, history file, functions, loops,
  if/case, command substitution, arithmetic, arrays, `translate`
  builtin, destructive-command guard.

## 0.1.0 — 2026-12-30

- First Rust shell: REPL, `-c`, scripts, parser, pipes,
  redirections, builtins, external commands.
