# MOULD Changelog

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
