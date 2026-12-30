# CHANGELOG — Translations

## Unreleased

- MOULD as the eighth language: `.mould` -> IR frontend (square
  brackets, `mould` shapes, manifest/capabilities, validation)
  and IR -> `.mould` backend; 14 new language-to-language programs
  (mould2rust/py/kotlin/node/c/cpp/ruby and reverse), 56 total.
  Pair tests for 56 directions and mould->rust, py->mould->rust
  conformance tests.

## 0.4.0 — 2026-12-30

- IR: basic classes (fields with defaults, one constructor,
  instance and static methods, field access/assignment, object
  creation), closures (including capturing, nested functions,
  returned from functions), ranges as values, slices,
  `in`/`not in`, conditional expressions, named and function
  types.
- Frontends for all 7 languages: each language's class and
  closure syntax; C: `struct` + `Name_new`/`Name_method(self)`
  folded into an IR class. Inheritance and other unsupported OOP
  constructs produce a clear error naming the construct.
- Backends: classes and closures in every target; C gets a
  struct plus functions and only non-capturing closures
  (hoisted), a capturing one is a clear error.
- More IR stdlib methods: map/filter/sum/min/max/first/last/
  index_of/insert/remove_at/slice/capitalize/title/is_empty/
  get/has_key/repeat/any/all/each/find/count_of/abs/reduce
  (with source-name aliases), C++ split/join/keys/values/reverse
  filled in.
- Tests: tests/oop_closures.rs (unit + execution-result
  conformance; ruby/kotlinc skipped when tools are missing),
  class/closure corpus in tests/conformance.rs. Nesting limit
  48 -> 32 (larger parser frames).

## 0.3.0 — 2026-12-30

- IR: lists, dicts, indexing, for-each, IR-known methods,
  math functions, basic try/except/throw.
- Type analysis: list element types, dict types, int+float
  promotion, function and method return types.
- Errors with line, column and construct name.
- Execution-result conformance tests (tests/conformance.rs),
  compatibility matrix in README PL+EN.
- Security audit (docs/audit.md): size/nesting limits instead of
  stack overflow, context-aware string/interpolation escaping
  (f-string/template/printf/Kotlin/Ruby), comment sanitization,
  keyword renaming, IR validation, `-o`/input refusing symlinks
  and FIFOs, `--run` in a random 0700 directory with no cwd
  binaries via PATH, non-UTF8 arguments without panic, regression
  tests in tests/security.rs.

## 0.2.0 — 2026-12-30

- 42 language2language programs: every pair among rust, py,
  kotlin, node, c, cpp, ruby, with `--run`.
- Automatic execution on language conflict in ZLOM and RDZA.

## 0.1.0 — 2026-12-30

- Bidirectional translators through a shared IR: Python, Kotlin,
  JavaScript/Node, C, C++, Ruby and Rust.
- Library (`translate`, `to_rust`, `from_rust`) and `translate` CLI.
