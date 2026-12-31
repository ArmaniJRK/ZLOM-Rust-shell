# CX80 — the x11 language: gets everything, writes everything

[Polski](README.md)

The CX80 name stays (the C+x8+0 brand), but since 0.3.0 there are
**11 cores** inside — Forge 0.3.0 builds 9 languages, CX80 0.3.0
mixes 11 in one program. CX80 is one program with syntax mixed
between 11 languages: **rust, mould, python, kotlin, node, c, cpp,
ruby, go, java, php**. Go/Java/PHP live only in CX80.
Syntax exchanges between languages inside one program and one
namespace: a variable set with Python syntax is visible in the
next line of Rust/MOULD/Ruby/Node syntax, and a function defined
in one syntax is callable from another.

```cx80
def dodaj(a, b):
    return a + b

x = 20
let y = dodaj[x, 22];
print[y]
console.log(y)
puts y
printf("C: %d\n", y)
System.out.println(y)
std::cout << y << std::endl;
fmt.Println("go:", y)
int java_y = y;
System.out.println("java: " + java_y);
echo "php: {$y}";
println!("{}", dodaj(3, 39))
```

Since 0.2.0 CX80 is an engine with language cores, since 0.3.0
**with 11 cores** (one per language: `src/cores/rust.rs`,
`mould.rs`, `python.rs`, `kotlin.rs`, `node.rs`, `c.rs`, `cpp.rs`,
`ruby.rs`, `go.rs`, `java.rs`, `php.rs`): each core
carries its syntax rules, detection, parsing into the shared
AST/IR, emit and check. `cx80 cores`, `cx80 core <language>
info|check|emit`, `cx80 engine`, `cx80 engine test` (self-test: 11 cores, 110
core-to-core directions with reparse, 42 proof). Embedding: the `cx80` library,
`Engine::new()` — example `examples/engine.rs`, architecture in
`docs/cx80-silnik.en.md`. The cores are frontends/backends over
the shared Translations IR subset, not native language
runtimes/VMs; go/java/php emit complete programs with their own
generators (`package main`, class `Main`, a `<?php` file), and
execution still goes through Rust.

The package guardian is **zlom-ai** (`cx80 check` / `cx80 guard`).
Rust core with a MOULD core beside it (the swapsrv pattern):
`cx80 mould check|info|emit|run file.mould`. Dependencies are
only the in-repo `translations` and `mould` crates.

**The Translations language2language scripts stay unchanged**:
the 56 pair programs (`py2rust`, `rust2mould`, ...) and
`translate` work as before. CX80 sits beside them and uses the
Translations library — it removes and replaces nothing there.

## Quick start

    cd Programs/cx80 && cargo build --release
    cx80 init demo            # modules in 11 languages + przyklad.cx80
    cx80 check demo           # zlom-ai guardian + syntax map
    cx80 run demo             # one program: 11 lines with 42
    cx80 run demo/przyklad.cx80
    cx80 syntax demo/przyklad.cx80
    cx80 emit rust demo       # whole program in clean Rust
    cx80 emit python demo/przyklad.cx80
    cx80 emit go demo/przyklad.cx80     # complete package main
    cx80 cores                # 11 engine cores
    cx80 pack demo -o demo.cx80.rdza
    cx80 verify demo.cx80.rdza
    cx80 unpack demo.cx80.rdza

## Package and .cx80 file

A package is a directory with a `Cx80.rdza` manifest and module
fragments of one program (manifest order, one namespace):

    package {
        name = "demo"
        version = "0.1.0"
        capabilities = []
    }
    guard {
        ai = "optional"
        strict = false
    }
    modules = [
        { name = "rust", language = "rust", file = "src/rust.rs" },
        { name = "python", language = "python", file = "src/python.py" },
    ]

Or one mixed `.cx80` file — without headers (syntax mixes line
by line) or with `@python`, `@rust`, `@mould` sections. Sections
and modules are still one program.

## Syntax exchange (subset)

- print: `print(x)`, `println!(x)` / `println!("... {}", x)`,
  `console.log(x)`, `puts x`, `printf("...%d...\n", x)`,
  `System.out.println(x)` / `System.out.printf("%d%n", x)`,
  `std::cout << x << std::endl`, MOULD `print[x]`,
  Go `fmt.Println(x)` / `fmt.Printf("%d\n", x)`, PHP `echo $x;`
- assignment: `let x = 1;`, `let mut x: i32 = 1;`, `var x = 1`,
  `val x = 1`, `const x = 1`, plain `x = 1`, C/Java types
  `int x = 1;` / `String s = "...";` / `boolean b = true;`,
  Go `x := 1` / `var x int = 1`, PHP `$x = 1;`
- functions: `fn f(a) { }`, `fn f[a] { }` (MOULD), `def f(a):` +
  indentation, `function f(a) { }`, `fun f(a) { }`,
  `def f(a) ... end`, C `int f(int a) { }`, Go
  `func f(a int) int { }`, Java `public static int f(int a) { }`,
  PHP `function f($a) { }`; `return` works everywhere, `main` is
  the entry point
- if/while: `if x > 0 { }`, `if x > 0:` + indentation,
  `if x > 0 ... end`; `else` / `elif` / `else if` / `elsif`
- for: `for i in range(n)`, `for i in 0..n`, `for i in 0..=n`,
  `for (let i = 0; i < n; i++)`, `for i in [1, 2, 3]`,
  `for (const x of xs)`, Go `for i := 0; i < n; i++ { }` /
  `for cond { }` / `for _, v := range xs { }`, Java/PHP
  `for (int i = 0; i < n; i++)` / `for ($i = 0; $i < n; $i++)`,
  PHP `foreach ($xs as $x) { }`
- interchangeable brackets: calls `f(x)` and `f[x]` in every
  syntax; blocks `{}`, indentation or `end`; comments `#`, `//`,
  `/* */`; optional semicolons
- values: `true/false/True/False`, `null/nil/None/nullptr`,
  `and/or/not` beside `&&/||/!`, lists `[1, 2, 3]`, Go
  `[]int{1, 2}`, Java `int[] t = {1, 2};`, PHP `$t = [1, 2];`,
  `a[0]`, `len(x)` / `x.len()` / `x.length` / `x.size()` / PHP
  `count($t)`, `xs.push(v)` / Go `xs = append(xs, v)` / PHP
  `$xs[] = v;`
- interpolation: `f"...{x}"`, `"...${x}"`, `"...#{x}"`, Kotlin
  `"$x"`, PHP `"{$x}"`, `println!("... {}", x)`, printf
  `%d/%s/%lld`, Go `fmt.Sprintf`, Java `String.format`,
  concatenation with `+`, `<<` and the PHP dot `.`
- `input()` / `read_line()` reads a line from stdin
  (`echo data | cx80 run program.cx80`)

A duplicate function definition in the one namespace is a BLOCK
in check — a clear error, not a silent overwrite.

## Commands

    cx80 init NAME [--force]
    cx80 check [path] [--json] [--require-ai]
    cx80 guard [path] [--watch] [--interval SEC] [--once]
    cx80 syntax [path]
    cx80 build [path] [-o dir]              # one binary program
    cx80 run [path] [--force] [-- args...]
    cx80 emit <language> [path]  # program in clean target syntax
    cx80 translate-all <language> [path] -o dir
    cx80 pack [path] -o file.cx80.rdza
    cx80 unpack file.cx80.rdza [dir] [--force]
    cx80 verify file.cx80.rdza
    cx80 list [path]
    cx80 languages
    cx80 mould check|info|emit|run file.mould
    cx80 -h

`build` produces one binary program in `build/` (binary, Rust
source and a `.rdza` descriptor with SHA-256 sums): mixed syntax
-> AST -> canonical Python -> Translations -> Rust -> rustc.
`emit` prints the whole program in the chosen language's syntax
(the exchange in the other direction). `syntax` shows the map:
line -> recognized origin syntax; check includes that map in its
report and JSON.

## The zlom-ai guardian

`check`/`guard` executes nothing from the package code. The audit:

- mixed-syntax parsing and one-namespace validation (duplicate
  functions, unknown variables/functions = BLOCK),
- a control translation of the program to Rust via Translations,
- a dangerous-pattern scan (exec/system/eval, `rm -rf`,
  curl/wget, network, file write/read, env secrets) against the
  capabilities declared in the manifest (`fs_read`, `fs_write`,
  `exec`, `network`, `env`): undeclared = BLOCK, declared =
  WARN; `strict = true` escalates WARN to BLOCK,
- findings consulted with `zlom-ai explain command` (binary from
  `CX80_ZLOM_AI_BIN`, beside cx80, from the repo
  `Programs/zlom-ai`, or PATH); without zlom-ai, built-in
  explanations and an explicit note apply,
- `--require-ai` or `guard.ai = "required"` in the manifest:
  without zlom-ai the verdict is BLOCK (guarding means it does
  not pass without the guardian),
- `guard --watch` re-audits after every file change, log
  `~/.cx80/guard.log` (0600).

Check verdicts and exit codes: OK = 0, WARN = 1, BLOCK = 2.
`run` checks first; BLOCK stops the start, conscious override is
`cx80 run --force`.

## Pack

`pack` writes one `.cx80.rdza` file with all languages at once
(manifest, modules, `przyklad.cx80`, README; for a `.cx80` file
just itself), SHA-256 per file. `verify` detects tampering or
corruption, `unpack` protects against path traversal and refuses
to unpack a tampered pack.

## Honest limits

- Mixing at the statement/construct level of the Translations IR
  subset: variables, functions, if/while/for, print, lists.
  Classes/inheritance/async/generics/closures/dictionaries are
  outside the subset = a clear error with a line number, no
  guessing.
- Recognition of some lines is canonical (e.g. `print()` treated
  uniformly, plain `x = 1` is python/ruby); the `cx80 syntax`
  map shows how CX80 understood it.
- Functions do not see global variables (pass a parameter);
  function types are inferred by the IR from calls, so one
  function used for both int and string may fail Rust compilation.
- `null` is a string sentinel `"null"` (the IR has no None):
  print and `== null` work, truthiness in if does not.
- Division `/` is Rust/C style (integer for integers);
  `print!`/`System.out.print` end the line like other prints.
- Go/Java/PHP only in CX80 and only the IR subset: Go goroutines/
  channels/interfaces/structs, Java classes/generics/threads
  (beyond the emitted `public class Main` wrapper), PHP classes/
  namespaces/composer = a clear error with a line number. The
  go/java/php emit is syntactically complete, but parameter/return
  types are inferred by the IR (mostly int64/long), so a program
  mixing types may need a manual fix in the emitted code.
- Emit to C/C++/node etc. goes through Translations; constructs
  outside their subset (e.g. explicit `str(number)` to C) end in
  a clear emit error, not a silent substitution.
- The guardian scan is a textual-pattern heuristic, not a
  sandbox; zlom-ai explanations are offline rules, not a language
  model. Pack SHA-256 sums detect tampering, but without a
  signing key an attacker can recompute them.

## Tests

    cargo test
