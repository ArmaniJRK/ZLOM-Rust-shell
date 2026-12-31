# Changelog

## 0.1.0

- CX80 — the x8 language: gets everything, writes everything.
  New program Programs/cx80: one program with syntax mixed
  between 8 languages (rust, mould, python, kotlin, node, c,
  cpp, ruby), one namespace, Rust core + MOULD core, -h, man,
  PL+EN.
- Mixed-syntax frontend: print in every flavour, let/var/val/
  const/plain assignments, fn/def/function/fun and C functions,
  if/while/for with {}, indentation and end blocks,
  interchangeable () and [] brackets, #, //, /* */ comments,
  f-string/${}/#{}/$x/println!/printf interpolation, lists,
  len, input(). Duplicate function in the one namespace = BLOCK.
- Cx80.rdza package with module fragments or one .cx80 file
  (with @language sections or without); init with 8 modules and
  a truly mixed przyklad.cx80.
- zlom-ai guardian: check/guard (audit, capabilities, syntax
  map, explain command consultation, --require-ai, --watch with
  ~/.cx80/guard.log), OK/WARN/BLOCK verdicts.
- build/run: one binary program via canonical Python and
  Translations to Rust; emit to each of the 8 languages; syntax
  shows the syntax map; pack/unpack/verify .cx80.rdza with
  SHA-256.
- Translations language2language scripts and translate
  unchanged; CX80 uses the Translations library.
