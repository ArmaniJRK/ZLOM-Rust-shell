# CX80 engine: 8 language cores

Since 0.2.0 CX80 is an **engine** with eight language cores — one
per ZLOM language: rust, mould, python, kotlin, node, c, cpp,
ruby. The 0.1.0 prerelease stays a snapshot of the previous
version.

## Architecture

```
 rust core ────┐
 mould core ───┤
 python core ──┤
 kotlin core ──┤   shared CX80 AST/IR       target-core emit
 node core ────┼─> (one namespace,     ──>  (clean language syntax)
 c core ───────┤    syntax map)
 cpp core ─────┤          │
 ruby core ────┘          ├─ check: zlom-ai guardian (capabilities,
                          │         BLOCK, --require-ai)
                          └─ build: canonical Python -> Translations
                                    -> Rust -> rustc (one program)
```

Each core is its own module `Programs/cx80/src/cores/<language>.rs`
with its own syntax rules: print/assignment/function forms,
comments, literals (`True`/`None`, `nil`, `nullptr`, ...), block
style, syntax-detection markers (scoring), and a proof snippet
printing 42. A core parses a fragment into the shared AST/IR,
emits the AST in its own syntax, and checks source (`check`). The
mixed-syntax parser uses the core registry: `@language` sections
and the syntax map are resolved through the cores, and package
modules are parsed by their language's core.

Honestly: the cores are frontends/backends over the shared
Translations IR subset, not full native runtimes/VMs of each
language — there is no embedded Python/Node interpreter or JVM.
Execution compiles the shared AST to Rust. Classes/async/
generics/dictionaries outside the subset are a clear error with
a line number.

The Translations language2language scripts (56 pair programs) and
`translate` stay unchanged — the engine uses the Translations
library and removes or replaces nothing in it.

## Engine CLI

    cx80 cores [--json]            8 cores: language, extension,
                                   parse/emit/check, core version
    cx80 core mould info           core rules + proof snippet
    cx80 core python check file.py check a fragment with a core
    cx80 core ruby emit mix.cx80   mixed file in the core's syntax
    cx80 engine                    engine architecture (alias silnik)
    cx80 engine test [--json]      self-test: each core parses its
                                   snippet, emits to the other 7,
                                   reparses, proof 42 after build

Existing commands (`init/check/guard/run/emit/syntax/pack/...`)
work as before, now routed through the engine.

## Embedding in a Rust program

The `cx80` library exposes `Engine` (example:
`Programs/cx80/examples/engine.rs`, `cargo run --example engine`):

```rust
use cx80::{Engine, Language};

let mut engine = Engine::new();
engine.on_event(|e| eprintln!("stage {} ok={}", e.stage.label(), e.ok));
let program = engine.parse_mixed("x = 20\nprint[x + 22]\n", "mix.cx80")?;
let python = engine.emit(Language::Python, &program)?;
let rust = engine.translate(Language::Python, Language::Rust,
                            "x = 20 + 22\nprint(x)\n")?;
let report = engine.pipeline("x = 42\nputs x\n", Some(Language::Mould));
```

API: `cores()`, `core(lang)`, `core_named(name)`, `detect(source)`,
`parse_mixed`, `parse_as`, `check_as`, `emit`, `translate`
(core -> IR -> core), `pipeline` (parse -> check -> emit with a
stage report), `load_package`, `check_package`/`check_loaded`
(zlom-ai guardian, verdict also sent to hooks), `emit_package`,
`build_package`, `run_binary`, `self_test`, `on_event` hooks
(stages and the guardian verdict).
