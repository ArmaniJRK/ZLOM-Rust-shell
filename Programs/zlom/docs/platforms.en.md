# ZLOM — platforms (matrix)

Honest status: **tested** = runs and is used on hardware;
**declared** = name/triple in `platform.rs`, not tested on
hardware; **prepared** = the code compiles for the target
(`cargo check`), POSIX features degrade to a clear error, but
nobody has run it on the target system yet.

| Platform | Aliases | Rust triple | Status |
|---|---|---|---|
| linux-x86_64 | Linux amd64 | x86_64-unknown-linux-gnu | tested |
| termux-aarch64 | android termux | aarch64-linux-android | tested (Armani's Moto G54) |
| android-arm64 | android aarch64 | aarch64-linux-android | declared |
| android-arm | android arm | armv7-linux-androideabi | declared |
| termux-arm | android termux (arm) | armv7-linux-androideabi | declared |
| linux-i386 | i686 | i686-unknown-linux-gnu | declared |
| windows-x86_64 | win64, windows | x86_64-pc-windows-gnu | prepared (compile-only) |
| macos-aarch64 | macos-arm64, darwin-arm64 | aarch64-apple-darwin | prepared (compile-only) |
| macos-x86_64 | macos-amd64, darwin, osx | x86_64-apple-darwin | prepared (compile-only) |

`zlom --platform` shows the detected platform, capabilities
(job-control/signals/raw-terminal/mux/sandbox) and the home
and zlom directories.

## Abstraction layer (`src/os.rs`)

One place answers: home directory (`$HOME` unix/Termux,
`%USERPROFILE%` Windows), ZLOM directory (`~/.zlom`
unix/macOS/Termux — deliberately the same layout;
`%APPDATA%\zlom` Windows; `ZLOM_HOME` overrides everywhere),
path and PATH-list separators (`:` unix, `;` Windows), exe
suffix (`.exe`) and library suffix (`.so`/`.dylib`/`.dll`),
PATHEXT, HOME/USER vs USERPROFILE/USERNAME variables, and
platform capability flags. Pure functions take an environment
getter, so Windows/macOS rules are unit-tested on Linux too.

## What works where

- **Linux / Termux**: everything — job control (Ctrl-C/Ctrl-Z,
  jobs/bg/fg), signals, raw editor, TUI, mux (PTY), sandbox
  `limits`, and `full` only on Linux x86_64/aarch64 (clear
  error in Termux, no silent downgrade).
- **macOS (prepared)**: unix, so job control, signals (BSD
  numbers: CHLD=20, CONT=19, STOP=17, TSTP=18), termios
  (tcflag_t = unsigned long, c_cc at 32, VMIN=16/VTIME=17),
  errno via `__error`, RLIMIT_* and TIOCGWINSZ have separate
  constants. Mux unavailable (PTY via Linux ioctls
  TIOCGPTN/TIOCSPTLCK) — clear error. Sandbox `full`
  unavailable (namespaces are Linux), `limits` via setrlimit.
  Not verified on hardware: termios/job-control behaviour.
- **Windows (prepared)**: REPL, `-c`, scripts, builtins,
  external commands via PATH+PATHEXT, background jobs (`&`,
  `jobs`, `fg`, `wait` — child handles kept in a registry in
  `sys.rs`, waiting via WinAPI), `kill` only TERM/KILL
  (TerminateProcess) and `kill -l`. Unavailable with a clear
  error: job control/`bg`/Ctrl-Z, POSIX signals beyond
  TERM/KILL, mux, TUI, sandbox `limits` and `full` (explicit
  `--sandbox=off` works), plugin host.fs (no O_NOFOLLOW).
  The editor degrades to line reading with a prompt (no raw
  mode). HOME is filled from USERPROFILE, config lives in
  `%APPDATA%\zlom`.

## Cross-compile checks

    rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin x86_64-apple-darwin
    cargo check --target x86_64-pc-windows-gnu
    cargo check --target aarch64-apple-darwin
    cargo check --target x86_64-apple-darwin

The `testy-platformy` matrix in `.gitlab-ci.yml` does the same
(workflow deliberately disabled with `when: never` — no GitLab
minutes). Native Windows can also use `x86_64-pc-windows-msvc`;
the declared triple is gnu because it can be checked from Linux.

## `platform.rs` copies

Canonical: `Programs/common/platform.rs`; identical copy in
`Programs/zlom/src/platform.rs`. The remaining copies
(`Programs/rdza/src/platform.rs`, `Programs/swapsrv/src/platform.rs`,
`Translations/src/platform.rs`) need the same update at their
next change — until then their `Platform::parse` does not know
windows/macos.
