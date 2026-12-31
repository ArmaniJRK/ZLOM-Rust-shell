# CX80 engine: 11 language cores

Since 0.2.0 CX80 is an **engine** with language cores, since
0.3.0 with eleven — rust, mould, python, kotlin, node, c, cpp,
ruby plus go, java, php only in CX80. The CX80 name stays (the
C+x8+0 brand); Forge 0.3.0 builds 9 languages, CX80 0.3.0 has
11 cores in one engine. The 0.1.0/0.2.0 prereleases stay
snapshots of previous versions.

## Architecture

```
 rust core ────┐
 mould core ───┤
 python core ──┤
 kotlin core ──┤   shared CX80 AST/IR       target-core emit
 node core ────┼─> (one namespace,     ──>  (clean language syntax)
 c core ───────┤    syntax map)
 cpp core ─────┤          │
 ruby core ────┤          ├─ check: zlom-ai guardian (capabilities,
 go core ──────┤          │
 java core ────┤          │
 php core ─────┘          │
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
a line number, likewise Go goroutines/channels/interfaces/
structs, Java classes/generics/threads (beyond the emitted
`public class Main` wrapper) and PHP classes/namespaces/composer.
The go/java/php emit uses dedicated generators producing complete
programs (`package main`, class `Main`, a `<?php` file);
parameter/return types are inferred by the IR (mostly int64/long).

The Translations language2language scripts (56 pair programs) and
`translate` stay unchanged — the engine uses the Translations
library and removes or replaces nothing in it.

## Engine CLI

    cx80 cores [--json]            11 cores: language, extension,
                                   parse/emit/check, core version
    cx80 core mould info           core rules + proof snippet
    cx80 core python check file.py check a fragment with a core
    cx80 core ruby emit mix.cx80   mixed file in the core's syntax
    cx80 engine                    engine architecture (alias silnik)
    cx80 engine test [--json]      self-test: each core parses its
                                   snippet, emits to the other 10
                                   (110 directions), reparses, proof 42

Existing commands (`init/check/guard/run/emit/syntax/pack/...`)
work as before, now routed through the engine.

## Embedding in a Rust program

The `cx80` library exposes `Engine` (example:
`Programs/cx80/examples/engine.rs`, `cargo run --example engine`):

```rust
use cx80::{CoreLanguage, Engine};

let mut engine = Engine::new();
engine.on_event(|e| eprintln!("stage {} ok={}", e.stage.label(), e.ok));
let program = engine.parse_mixed("x = 20\nprint[x + 22]\n", "mix.cx80")?;
let python = engine.emit(CoreLanguage::Python, &program)?;
let rust = engine.translate(CoreLanguage::Python, CoreLanguage::Rust,
                            "x = 20 + 22\nprint(x)\n")?;
let go = engine.translate(CoreLanguage::Php, CoreLanguage::Go,
                          "$x = 42;\necho $x;\n")?;
let report = engine.pipeline("x = 42\nputs x\n", Some(CoreLanguage::Mould));
```

API: `cores()`, `core(CoreLanguage)`, `core_named(name)`,
`detect(source)`,
`parse_mixed`, `parse_as`, `check_as`, `emit`, `translate`
(core -> IR -> core), `pipeline` (parse -> check -> emit with a
stage report), `load_package`, `check_package`/`check_loaded`
(zlom-ai guardian, verdict also sent to hooks), `emit_package`,
`build_package`, `run_binary`, `self_test`, `on_event` hooks
(stages and the guardian verdict).
