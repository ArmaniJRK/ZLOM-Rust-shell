# ZLOM — a shell in Rust

ZLOM 0.5.0 is a bash/sh-style shell written entirely in Rust,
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

Auto-translation: a foreign-language file (`./script.py`, `.rb`,
`.js`, `.kt`, `.c`, `.cpp`, foreign shebang) is automatically
translated to Rust via Translations and run. Disable with
`ZLOM_NO_AUTOTRANSLATE=1`.

Transport: the `tor on|off|status` builtin sets a SOCKS5 proxy
for child commands. The `rdza`, `cola` and `swapsrv` builtins
find the bundled programs from `Programs/`.

Build and test:

    cargo test
    cargo build --release
    ./target/release/zlom

Details and limits: the repository root README. Polish:
[README.md](README.md).
