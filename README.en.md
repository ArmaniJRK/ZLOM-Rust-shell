# ZLOM — a shell in Rust

ZLOM is a bash/sh-like shell written entirely in Rust.
Zero external dependencies — standard library only,
so it builds offline anywhere cargo runs.

The code lives in the `Programs/zlom/` directory.

## Building and running

In Termux or on any Linux:

cd Programs/zlom
cargo build --release
./target/release/zlom

Modes:

- `zlom` — interactive REPL; the prompt shows the current directory
  and the last command's exit status when non-zero.
  Sources `~/.zlomrc` at startup if it exists.
- `zlom -c "command"` — run one command.
- `zlom script.zlom` — run a script.
- `zlom --help`, `zlom --version`.

The exit code is the last command's status.

Tests:

cd Programs/zlom
cargo test

## What works in v0.1.0

- Words with single/double quotes and `\` escapes, `#` comments.
- Variable expansion `$VAR`, `${VAR}`, `$?` (status), `$$` (PID),
  tilde `~`, word splitting of unquoted results.
- Glob `*`, `?`, `[...]` (sorted; no match stays literal, like sh).
- Assignments `VAR=value` — for the session or per-command.
- Operators: pipe `|`, redirects `>` `>>` `<` `2>` `2>>`,
  sequence `;`, `&&`, `||`, background `&` (prints `[id] pid`).
- External commands via PATH; not found = status 127,
  permission denied = 126.
- Builtins: `cd` (also `-` and `~`), `pwd`, `echo` (`-n`, `-e`),
  `export`, `unset`, `env`, `set`, `exit`, `help` (also `help cd`),
  `history` with `!!` and `!n` expansion, `alias`/`unalias`,
  `source`/`.`, `true`, `false`, `test`/`[ ... ]`
  (`-e -f -d -z -n = != -eq -ne -lt -le -gt -ge !`),
  `which`, `type`, `jobs`, `fg`, `wait`, `kill`.
- Builtins work in pipelines and with redirects.
- In-memory session history, aliases, `~/.zlomrc` on interactive start.

Examples:

echo hello $USER | tr a-z A-Z
X=zlom; echo $X ${X}!
grep -r TODO . > out.txt 2> errors.txt
cd ~/projects && ls *.rs || echo none
sleep 5 & jobs; wait; echo done
alias ll='ls -la'

## Honest limits of v0.1.0

- No terminal job control: Ctrl-C in the REPL kills the shell,
  because SIGINT cannot be caught without the libc crate.
  No Ctrl-Z / process suspension.
- No Tab completion, no line editing beyond the terminal's own,
  history is in-memory only (not saved to a file).
- No functions, loops (`for`/`while`), `if`, `case`, command
  substitution `$(...)`, arithmetic `$((...))`, arrays, or
  positional parameters. A script is one command per line.
- Glob only in the last path component (`*.rs`, `src/*.rs` work,
  `*/main.rs` does not).
- A builtin in a pipeline does not read stdin (echo/test ignore it);
  `kill` delegates to an external `/bin/kill` or `kill` from PATH.
- An alias defined on a line takes effect from the next line, like bash.

## Layout

- `Programs/zlom/src/main.rs` — modes, REPL, prompt, history.
- `Programs/zlom/src/lexer.rs` — tokenizing, quotes, `$...`.
- `Programs/zlom/src/parser.rs` — command grammar.
- `Programs/zlom/src/expand.rs` — tilde, variables, word splitting, glob.
- `Programs/zlom/src/builtins.rs` — built-in commands.
- `Programs/zlom/src/exec.rs` — pipelines, redirects, background, processes.
- `Programs/zlom/src/shell.rs` — shell state.
- `Programs/zlom/tests/integration.rs` — end-to-end binary tests.

## Translations

The `Translations/` directory holds bidirectional code translators
between Rust, Python, Kotlin, JavaScript (Node.js), C, C++ and
Ruby — a Rust library plus the `translate` CLI that programs can
use to automatically translate scripts to Rust and back.
Details: `Translations/README.en.md`.

## License

MIT, see `LICENSE`.
