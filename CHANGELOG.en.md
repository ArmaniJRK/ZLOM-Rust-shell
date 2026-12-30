# Changelog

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
