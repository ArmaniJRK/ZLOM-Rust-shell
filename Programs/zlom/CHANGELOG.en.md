# CHANGELOG — ZLOM

## Unreleased

- Login shell (critical fix, version 0.6.0-alpha.2):
  `zlom -l`/`--login`, `-i`/`--interactive`, `-li`/`-il`/
  `-lic "command"` combinations, argv0 `-zlom`, `--` and
  positional scripts like bash/sh. Before this, ZLOM as the
  default Termux shell died on `unknown option: -l` (code 2)
  and every session ended immediately. Login loads
  `~/.zlom_profile`, then `~/.zlomrc` and plugins; `-c` still
  takes a `$0` name and arguments, unknown options still exit
  with code 2.

- Automation (`src/automation.rs`): `cron` builtin and CLI
  (cyclic jobs: `--every`, 5-field crontab-style schedules
  with lists/ranges/steps and names, `@daily`-style aliases,
  `run-due`, `--detach/--stop` daemon), `queue` (sequential
  task queue: priorities, `--retries`/`--retry-delay`,
  pending/running/done/failed/cancelled statuses,
  `--detach/--stop` worker), and `notify` (opt-in error
  notifications: `~/.zlom/notifications.log`, terminal bell,
  `notify-send`/`termux-notification`; `notify run --
  COMMAND`, `watch --notify-on-error`). State in
  `~/.zlom/cron.rdza`/`queue.rdza`/`notify.rdza` (.rdza
  format, 0600/0700, no symlinks, own files/scripts only,
  flock, atomic writes); jobs run with a sanitized PATH,
  the strict guard, and optional `--timeout` and
  `--sandbox limits|full` (full only for `--script`).

- Android tools in ZLOM and COLA: `android`/`flash`/`serial`
  builtins and `cola android|flash|serial|usb` (adb/fastboot,
  heimdall, usb_modeswitch, putty/plink, picocom), device
  detection, own-device flashing with `--confirm <serial>`,
  `--dry-run` with image SHA-256, partition allowlist,
  unlock/FRP/erase rejected; `cola apk install|run` via adb.
  RDZA packages: repo/android-tools-index.json and source
  descriptors Programs/rdza/packages/{heimdall,usb-modeswitch,putty}.
  Docs: docs/android-tools.en.md.

- Mouse and touch (SGR 1006, `src/mouse.rs`): shared report
  parser and gesture recognition (tap, double-tap, long-press,
  swipe); in Termux touch arrives as mouse events, pinch-zoom
  stays with Termux (font size). Editor: click places the cursor
  (CPR finds the prompt row, wrapped lines included), drag
  selects and copies via OSC 52, double-click/long-press selects
  a word, wheel and swipe walk history, left/right swipe moves
  by word, right click accepts the suggestion. TUI: clickable
  tabs/rows, double-click = Enter, wheel, swipe view/page,
  right click = Esc. Mux: dragging a border resizes the pane
  (10-90% ratio in the layout, saved as `V50(...)`, old layouts
  still readable), status-bar window click, double-click pane
  zoom, vertical swipe pages. Disable: `ZLOM_MOUSE=0` /
  `ZLOM_NO_MOUSE=1`.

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

- Cross-platform: abstraction layer `src/os.rs` (home/config:
  $HOME/~/.zlom unix/Termux/macOS, %USERPROFILE%/%APPDATA%\zlom
  Windows, ZLOM_HOME overrides; PATH separators `:`/`;`, .exe
  suffix, PATHEXT, capability flags), windows-x86_64,
  macos-aarch64 and macos-x86_64 platforms in platform.rs
  (parse/triple/detect; copy synced with Programs/common, the
  rdza/swapsrv/Translations copies still need the same update).
  Still tested on Linux x86_64 and Termux aarch64 (G54);
  Windows/macOS prepared compile-only (cargo check for the
  gnu/darwin targets): macOS gets BSD constants (signals,
  termios, errno via __error, RLIMIT, TIOCGWINSZ, O_NOFOLLOW),
  Windows degrades job control/bg, mux, TUI and sandbox
  limits/full to clear errors, kill works for TERM/KILL
  (TerminateProcess), background jobs via a child-handle
  registry + WinAPI, the editor reads lines with a prompt.
  `zlom --platform` shows capabilities and directories. CI
  windows/macos matrix in .gitlab-ci.yml (workflow still
  when: never). Details: docs/platforms.en.md.

- Atom One Dark theme: `ZLOM_THEME=atom` / `theme = "atom"` —
  colorful prompt, syntax highlighting, suggestion ghost, mux
  status bar and TUI tabs in the One Dark palette; truecolor
  with COLORTERM=truecolor, 256-color fallback, NO_COLOR /
  ZLOM_NO_COLOR disables colors (src/theme.rs).
- Secure plugin system: per-plugin limits (`limits { cpu_secs,
  memory_mb, max_output_kb }`, setrlimit also under sandbox=full,
  output cap), network allowlist `permissions.network_hosts` +
  `host.net.check`, package signing (`plugin sign|verify`,
  plugin.integrity.rdza SHA-256 + HMAC-SHA256, verified before
  local and registry install, `--require-signature`), native .so
  isolation in a `plugin-native-helper` process with limits and
  bubblewrap under full; in-process only via
  `--trust-native-inprocess`.
- Mux 2: many clients per session, token sharing
  (`mux share [--rw]`, read-only guest, owner by UID,
  `mux unshare`, `mux clients`), persistent daemon sessions,
  pane layout save/restore (autosave, `mux new --restore`,
  `save-layout`/`layout`), clipboard and selection (v/y, mouse,
  OSC 52, Ctrl-B ] paste), wide Unicode chars, alternate screen
  and IL/DL/DCH/ICH/scroll-region sequences, SGR mouse (focus/
  scroll/select, forwarding to apps), window moving Ctrl-B </>,
  `mux new-window`.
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
