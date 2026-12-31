# ZLOM-EDIT — text/code editor

Text and code editor for the ZLOM environment. Rust core
(buffer, undo/redo, find/replace, syntax highlighting, safe
saving) with a MOULD core beside it, like the other programs
in `Programs/`. Zero dependencies beyond this repo's own
`mould` and `translations` crates.

## Running

    cd Programs/zlom-edit && cargo build --release
    ./target/release/zlom-edit file.rs        # TUI
    ./target/release/zlom-edit new.mould      # new files are fine

Without a terminal (TTY), `zlom-edit FILE` does not fake a TUI —
it prints the file with line numbers, like `cat`.

## TUI

Alternate screen, line numbers, syntax highlighting, status bar
(file, language, Ln/Col, `*` = unsaved changes). Raw mode via
the external `stty` (Termux and Linux); previous terminal
settings are always restored, including on error.

| Key | Action |
|---|---|
| arrows, Home/End, PgUp/PgDn | move cursor |
| Ctrl-S | save (asks for a name if untitled) |
| Ctrl-Q | quit (twice when there are changes) |
| Ctrl-F | find (next hit, wraps) |
| Ctrl-R | replace all |
| Ctrl-Z / Ctrl-Y | undo / redo |
| Ctrl-K | delete line (undo restores it) |
| Ctrl-A / Ctrl-E | line start / end |
| Ctrl-T | check MOULD (shapes and capabilities) |
| Ctrl-L | refresh terminal size |
| Tab | 4 spaces |

## Non-interactive modes

    zlom-edit cat [--no-number] [--color=always|never] [--lang L] FILE
    zlom-edit highlight FILE          # ANSI syntax only
    zlom-edit info FILE               # language, lines, bytes
    zlom-edit insert FILE LINE TEXT...
    zlom-edit append FILE TEXT...
    zlom-edit replace-line FILE LINE TEXT...
    zlom-edit delete-line FILE LINE
    zlom-edit find [-i] FILE PATTERN  # line:column: text
    zlom-edit replace [--first] FILE OLD NEW
    zlom-edit languages
    zlom-edit line FILE               # commands from stdin

Line numbers are 1-based. `find` with no hits and `replace`
with no replacements exit 1 (like grep); usage errors exit 2.

Line mode (`line`) reads commands from stdin, so it works in
scripts and tests: `print`, `insert N TEXT`, `append TEXT`,
`replace N TEXT`, `replace OLD => NEW`, `delete N`,
`find PATTERN`, `undo`, `redo`, `save`, `info`, `quit`.
EOF or `quit` without `save` discards changes.

## Syntax highlighting

Language detected by extension (`--lang` forces it): Rust,
MOULD (call brackets `[]` highlighted), Python, JavaScript,
TypeScript, C, C++, Kotlin, Ruby, Shell, Go, Java, Markdown,
TOML/RDZA (including `Cargo.rdza`), JSON, HTML, CSS, plain text.
Colors: keywords, strings, numbers, comments (block comments
span lines), types, function calls, Rust macros and lifetimes,
`#[...]` attributes. Stripping ANSI codes from the output gives
exactly the original text.

## MOULD core

    zlom-edit mould check FILE.mould   # validation, shapes, capabilities
    zlom-edit mould info FILE.mould    # manifest, capabilities, shapes
    zlom-edit mould emit FILE.mould    # emit Rust source
    zlom-edit mould run FILE.mould     # compile with rustc + run

Pattern from `Programs/swapsrv/src/mould_core.rs`: source up to
2 MiB, private 0700 temp directory, time limits (rustc 60 s,
program 10 s) and output caps (1 MiB per stream).

## Safe saving

- Atomic: temp file in the same directory (`O_EXCL`, 0600,
  random name), fsync, rename, directory fsync. Readers see the
  old or the new content, never half of it.
- Existing file permissions preserved; new files get 0600.
- Symlinks: saving is refused unless `--follow-symlinks`
  (then we write to the canonical target, symlink stays).
- File changed on disk since opening: error unless `--force`.
- Opening: regular files only, UTF-8, no NUL bytes (binaries
  refused), up to 32 MiB. Line-ending style (LF/CRLF) preserved.

## Limits (honestly)

- Undo stores whole-buffer snapshots (up to 200 steps); typing
  undoes character by character. Big files use more memory.
- Rename does not preserve owner, xattrs or ACLs — only mode.
- Highlighting is a tokenizer, not a parser: nested Rust block
  comments and raw strings (`r#"..."#`) may color imperfectly;
  file content never changes.
- The TUI needs `stty`; without it, use the non-interactive
  modes and `line`. Width is counted in characters, not columns
  (wide CJK/emoji characters can misalign the cursor).
- Between the symlink check and rename there is a theoretical
  race window (TOCTOU) in directories writable by others.
