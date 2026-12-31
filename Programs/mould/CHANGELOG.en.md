# MOULD Changelog

## Unreleased
- File modules: import geo; / import geo.punkt as p; loads
  geo.mould or geo/mod.mould relative to the importing file (entry
  directory tree only), geo.* namespace, use geo.Punkt; /
  use geo.{...}; / use geo.*; unqualified, module let constants,
  cycles and missing members as compile errors. mouldc compiles
  from file; API: compile_file_to_rust,
  compile_to_rust_with_modules, parse_file_with_info.
- User generics like list[T]: fn ident[T][x: T] -> T,
  mould Pudelko[T] { wartosc: T; }, inference and explicit type
  arguments ident[int][42], type checking (inference conflicts,
  argument/field/annotation/return compatibility, unknown types)
  and monomorphization before the IR (ident__int, Pudelko__int,
  geo__ident__int), 512-instance limit. Translations: the frontend
  monomorphizes for every target language, mould2rust/mould2py
  resolve imports from file, the MOULD backend emits the
  monomorphized form.

## 0.1.1
- Square brackets instead of parentheses: fn main[] { }, print[x],
  Punkt[20, 22]; legacy () accepted, formatter converts to [].
  [a, b] list, [a] grouping, [a,] one-element list.
- mouldc fmt: source formatter (idempotent, --check, comments and
  shebang preserved), permissions = [fs_read] rewritten to clean
  permissions = fs_read.
- mouldc suggest: ZLOM-style suggestions (keywords, shapes and fields,
  capabilities, stdlib, types, methods, did-you-mean typos, rule
  hints), --file/--json; mouldc and MOULD word tables in ZLOM
  suggestions (Tab, ghost text, typos).
- Hardening: expression depth guards, capability validation,
  duplicate classes/fields/methods/parameters, main signature,
  net_fetch helper, capability helpers only for actually called
  functions, Polish letters in names transliterated to ASCII.
- Tests: valid program corpus, invalid programs with clear errors
  and no panics, parser and formatter fuzzing.

## 0.1.0
- MOULD language: Translations IR frontend, mouldc build/run/check/emit, classes, closures, basic types, stdlib, COLA/RDZA/ZLOM integration.
