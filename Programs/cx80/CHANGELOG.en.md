# Changelog

## 0.2.0

- CX80 is an engine with 8 language cores: separate modules
  src/cores/{rust,mould,python,kotlin,node,c,cpp,ruby}.rs, each
  with syntax rules (print/assignments/functions/comments/
  literals), detection scoring, parsing into the shared AST/IR,
  emit, check and a 42 proof snippet. The mixed-syntax parser
  and package modules go through the core registry.
- Engine src/engine.rs + library API (Engine::new, cores,
  parse_mixed/parse_as, emit, translate core->IR->core,
  parse->check->emit pipeline with a report and hooks, zlom-ai
  guardian check, build/run, self_test); the CLI runs through
  the engine.
- New commands: cores/rdzenie, core <language> info|check|emit,
  engine/silnik, engine test (parse + emit to 7 cores + reparse
  + 42 proof, --json). Embedding example examples/engine.rs,
  docs/cx80-silnik.en.md, wrapper capabilities engine/cores.
- Parser: C/C++ casts (long long)(x) in the subset.
- Limits: cores are frontends/backends over the Translations IR
  subset, not native runtimes/VMs; execution via Rust.
  Language2language scripts and translate unchanged.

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
