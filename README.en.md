# ZLOM — a shell in Rust

ZLOM is a bash/sh-like shell written entirely in Rust.
Zero external dependencies — the only exception is this repository's
own `translations` crate (`Translations/`, the `translate` builtin),
so building `Programs/zlom` requires the `Translations/` directory
in the repo. Signals, process groups and termios go through our own
libc FFI (`Programs/zlom/src/sys.rs`), no `libc` crate — it builds
offline anywhere cargo runs (Linux, Termux).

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
cap, default 1000) and loaded at startup; `history`, `!!`, `!n`
work like in bash.

Tests:

cd Programs/zlom
cargo test

## What works in v0.2.0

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
  command, builtin, time, hash, trap (EXIT/INT), translate.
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

Examples:

echo hello $USER | tr a-z A-Z
for i in 1 2 3; do echo $i; done
x=$(echo substitution); echo $((6*7))
sleep 5 & jobs; fg
translate --run program.py

## Auto-translation on language conflict

The language-to-language commands (`py2rust`, `rust2py`, ... —
42 programs from `Translations/`, every direction) run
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

## Honest limits of v0.2.0

- No associative arrays (`declare -A`), coprocesses, extglob
  (`@(...)` etc.); `BASH_REMATCH` holds only the whole match,
  no capture groups.
- `trap` only EXIT and INT; the INT trap runs between commands
  (it does not interrupt a builtin/function mid-run), and in the
  line editor Ctrl-C cancels the line without running the trap.
- `read -s` is accepted but terminal echo is not disabled;
  `read -t` is accepted, the timeout is not enforced.
- Aliases expand at the start of a segment (after `;` and newline),
  not after `&&`/`||`/`|` on the same line.
- Job control: a compound construct/builtin in the foreground runs
  in the shell process — Ctrl-Z will not stop it (external commands
  and forked jobs do stop). Completion counts character width as 1
  (wide characters may misalign the cursor).
- `translate` covers a language subset (variables, expressions,
  prints, if/else, while, range loops, functions); the rest gives
  a clear error with a line number. `--run` needs rustc ($RUSTC/PATH).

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
