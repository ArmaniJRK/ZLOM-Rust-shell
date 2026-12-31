# Changelog

## 0.1.0

- ZLOM-EDIT: text/code editor, Rust core + MOULD core beside it
  (this repo's `mould` and `translations` crates, zero other
  dependencies), Cargo.toml and Cargo.rdza manifests like the
  other programs in Programs/.
- Terminal TUI: raw mode via stty (settings always restored),
  alternate screen, line numbers, syntax highlighting, status
  bar, Ctrl-S/Ctrl-Q/Ctrl-F/Ctrl-R, Ctrl-Z/Ctrl-Y undo/redo,
  Ctrl-K delete line, Ctrl-T check MOULD, save-as prompt for
  untitled buffers.
- Non-interactive modes: cat (line numbers, color auto/always/
  never, --lang), highlight (ANSI), info, insert/append/
  replace-line/delete-line, find (line:column, -i),
  replace (--first), languages, and line — stdin commands
  with undo/redo/save for scripts and tests.
- Highlighting by extension: Rust, MOULD ([] brackets),
  Python, JavaScript, TypeScript, C, C++, Kotlin, Ruby, Shell,
  Go, Java, Markdown, TOML/RDZA, JSON, HTML, CSS; block
  comments and triple strings span lines; stripping ANSI
  gives the original.
- MOULD core (pattern from swapsrv/src/mould_core.rs):
  zlom-edit mould check|info|emit|run file.mould, 2 MiB source
  limit, time and output caps, private 0700 directory.
- Safe atomic saving: O_EXCL 0600 temp file in the same
  directory, fsync, rename, directory fsync; existing file
  permissions preserved, new files 0600; symlinks refused
  without --follow-symlinks; on-disk changes since opening
  require --force; binaries and files over 32 MiB refused.
- -h/--help, -V/--version, man page man/zlom-edit.1,
  README.md + README.en.md, unit and CLI tests.
