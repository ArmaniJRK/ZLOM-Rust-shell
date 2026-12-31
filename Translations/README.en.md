# Translations — code translators in every direction

Bidirectional translators between **Rust, Python, Kotlin,
JavaScript (Node.js), C, C++ and Ruby**, written entirely in Rust,
zero external dependencies, offline core (no network or
Tor/HTTPS transport needed; calling programs handle networking). Programs can use them as a library and
automatically translate scripts and programs written in another
language to Rust — and back.

## Architecture

A shared intermediate representation (IR) of the supported language
subset. Every language has a frontend (source -> IR) and a backend
(IR -> source), so N languages need 2N converters, not N² — and
every pair works, including Python -> Ruby without Rust involved.

- `src/ir.rs` — the intermediate representation.
- `src/lexer.rs`, `src/parser.rs` — shared lexer and expression parser.
- `src/python.rs`, `src/ruby.rs`, `src/brace.rs` — frontends
  (brace covers Rust/Kotlin/JS/C/C++).
- `src/emit.rs` — backends for all languages.
- `src/lib.rs` — library API, `src/main.rs` — the `translate` CLI,
  `src/cli.rs` — shared language-to-language CLI, `src/bin/` — 56 programs.

## CLI

cd Translations
cargo build --release
./target/release/translate --from python --to rust script.py
./target/release/translate --to python program.rs -o program.py
cat script.rb | ./target/release/translate --from ruby --to rust
./target/release/translate --list

Without a file it reads stdin, without `-o` it writes stdout.
The source language can be omitted when the file has a known
extension; the target defaults to `rust`.

## API for programs

```rust
use translations::{translate, to_rust, Language};

let rust = to_rust("x = 40 + 2\nprint(x)\n", Language::Python)?;
let python = translate(&rust, Language::Rust, Language::Python)?;
```

`translate(source, from, to)` works for every language pair.
`parse(source, from)` and `generate(program, to)` expose the IR.

## Supported subset

In all languages, in every direction:

- variables and assignments (`=`, `+=`, `-=`, `*=`, `/=`, `%=`),
  int/float/string/bool literals,
- arithmetic, comparison and logical expressions, `**`, `//`,
- printing: `print`/`println!`/`console.log`/`puts`/`printf`/
  `std::cout`,
- string interpolation: f-strings, template literals, `#{...}`,
  `$x`/`${...}`, `format!`/`println!` with `{}`,
- `if`/`else` (also `elif`/`elsif`), `while`,
- range loops: `range(...)`, `0..n`, `0 until n`,
  `for (i = 0; i < n; i++)`, `(0...n).each do |i|`, with step,
- functions with parameters, `return`, function calls,
- `break`/`continue` (Ruby: `next`), comments,
- lists and dicts (literals, indexing `xs[i]`/`d[k]`,
  `xs[i] = v`), for-each loops,
- IR-known methods: `upper/lower/trim/split/join/replace/contains/
  starts_with/ends_with/append/pop/len/keys/values/sort/reverse/
  map/filter/sum/min/max/first/last/index_of/insert/remove_at/
  slice/capitalize/title/is_empty/get/has_key/repeat/any/all/
  each/find/count_of/abs/reduce` (source names mapped, e.g.
  `toUpperCase`, `upcase`, `strip`, `includes`, `select`, `fold`),
- basic classes: fields (with defaults), one constructor,
  instance and static methods, field access/assignment, object
  creation in source-language syntax (`Counter(5)`,
  `new Counter(5)`, `Counter.new(5)`, `Counter::new(5)`, Rust
  struct literal); a C target gets a `struct` plus
  `Counter_new`/`Counter_inc(self, ...)` functions, and C source
  in that shape is folded back into an IR class,
- closures: `lambda`, nested functions, JS arrows, Rust
  `|x| ...`, Ruby blocks/`->(x)`, Kotlin `{ it * 2 }`, C++
  `[&](x) { ... }`; they capture surrounding variables (Python
  `global`/`nonlocal` regenerated; a function returning a closure
  works in Rust/C++/JS/Python), higher-order methods
  `map/filter/any/all/find/reduce/each` take a closure or a
  function name,
- ranges as values (`range(...)`, `0..n`, `0 until n`, step),
  slices `xs[a:b]`, `in`/`not in`, conditional expressions
  (`a if c else b`, `c ? a : b`, `if c { a } else { b }`),
- math functions `abs/sqrt/floor/ceil/round/pow/min/max`,
  conversions `int/float/len`,
- basic exceptions: `try/except|catch|rescue/finally|ensure`,
  `raise/throw` (Rust handler and C targets: clear error).

IR type analysis: i64/f64/String/bool, list element types, dict
key/value types, int+float promotion to float (with casts when
emitting Rust/Kotlin/C/C++), string concatenation, function and
method return types. Emitting to Rust/C/C++/Kotlin adds annotations
and `let mut`/`var`; dynamic targets strip types. Parameters of
unknown type get the integer type.

A translator does not mean full language compatibility. Short
compatibility matrix (construct × target):

| construct | rust | py | node | kotlin | c | cpp | ruby |
|---|---|---|---|---|---|---|---|
| variables, if/while/for-range, functions | yes | yes | yes | yes | yes | yes | yes |
| lists, indexing, for-each, append | yes | yes | yes | yes | no | yes | yes |
| dicts | yes | yes | yes | yes | no | yes | yes |
| string/list methods (extended) | yes | yes | yes | yes | no | yes | yes |
| try/except + throw | no* | yes | yes | yes | no | yes | yes |
| basic classes (fields/ctor/methods/static) | yes | yes | yes | yes | partial** | yes | yes |
| closures (incl. capturing) | yes | yes | yes | yes | partial*** | yes | yes |
| inheritance, imports, async, generics | no | no | no | no | no | no | no |

*Rust: `throw` is `panic!`, a try/except handler is a clear error
(use Result). **C: a class is a `struct` plus functions, with no
list/dict fields. ***C: only a non-capturing closure assigned to a
variable (hoisted function); a capturing one is a clear error. Translation errors carry line, column and construct
name. Conformance tests (`tests/conformance.rs`) execute a corpus
after translation and compare stdout.

## Language-to-language programs

Besides `translate`, the crate builds 56 separate programs, one per
ordered language pair (7 languages, every direction). Names are
`<from>2<to>` in short names: `py` = Python, `node` = JavaScript,
the rest unabbreviated (`rust`, `kotlin`, `c`, `cpp`, `ruby`).
There are no `python2rust`/`js2rust` aliases — `py` and `node` are
canonical.

    c2cpp c2kotlin c2node c2py c2ruby c2rust
    cpp2c cpp2kotlin cpp2node cpp2py cpp2ruby cpp2rust
    kotlin2c kotlin2cpp kotlin2node kotlin2py kotlin2ruby kotlin2rust
    node2c node2cpp node2kotlin node2py node2ruby node2rust
    py2c py2cpp py2kotlin py2node py2ruby py2rust
    ruby2c ruby2cpp ruby2kotlin ruby2node ruby2py ruby2rust
    rust2c rust2cpp rust2kotlin rust2node rust2py rust2ruby

Each works the same way:

py2rust [file] [-o output]
py2rust [file] --run [-- program-args...]
cat script.py | py2rust
rust2py program.rs -o program.py

No file means stdin, no `-o` means stdout. `--help` shows the
direction and an example, `--version` the version. Exit codes:
0 ok, 1 translation/runtime error, 2 usage error.

`--run` translates and immediately runs the result in the target
language: Rust via `rustc`, Python via `python3`, JavaScript via
`node`, Ruby via `ruby`, C via `cc`, C++ via `c++` — a missing
program in PATH is a clear error. Kotlin `--run` is not supported
(no assumed `kotlinc`): translate to a file and compile manually.
Compilation happens in a private 0700 temp directory.

Install all programs at once:

cargo install --path Translations
# or:
sh Translations/scripts/install.sh ~/.local/bin

In the ZLOM shell these commands also run automatically on a
language conflict: `./script.py`, `script.py`, `zlom script.py`
and `source script.py` invoke the `py2rust --run` equivalent
themselves (details in the repo root README).

## Security

Translating untrusted code should neither crash the translator nor
inject code into the output: source-size (2 MiB) and nesting (32)
limits, context-aware string/interpolation escaping (f-strings,
template literals, `printf`, Kotlin `$`, Ruby `#{`), comment
sanitization, target-language keyword renaming, `-o` refusing to
follow symlinks (new files 0600), `--run` in a random 0700 directory
with no current-directory binaries via PATH. Details and limits:
`docs/audit.md` (Polish). Note: `--run` executes code with the
user's privileges — it is not a sandbox.

## Honest limits of v0.4.0

- Only the subset above. Classes are basic: no inheritance,
  interfaces/traits, visibility (C++ fields/methods come out
  public, Ruby always `attr_accessor`), overloads or default
  parameters, destructors, metaclasses, custom operators. No
  imports and modules, async, pointers and memory management,
  macros, generics. Lists/dicts/methods do not work for a C target.
- Stdlib method names are reserved by name and arity: a user
  method with the same name and arity as a stdlib method is
  treated as the stdlib one.
- Field/method types are inferred from annotations, defaults and
  call-site literals; an unknown type is int, so an ambiguous
  program may not typecheck in typed targets. A closure-typed
  field does not work for a Rust target.
- A multi-statement closure as a value (argument) does not work
  for a Python target — assign it to a variable (nested `def`).
  An early `return` inside a closure does not work for a Kotlin
  target. Capture semantics differ between languages (reference,
  Rust `move` for a returned closure, C++ copy for a returned
  closure).
- `first`/`last`/`find`/`get`/`index_of` on an empty list or a
  missing key/element behave like the target language
  (panic/undefined/nil/None/-1). String `slice` uses target
  indices (Rust: bytes, may panic off ASCII).
  `capitalize`/`title` are simple/ASCII in several targets.
- An unsupported construct produces a clear error naming the line
  and the construct instead of a silent mistranslation.
- String concatenation with `+` does not work for a C target;
  neither does interpolation outside `printf` (C has no strings).
- Number semantics: int is i64/`long long`/`Int`, float is
  f64/`double`/`Double`; overflow and precision may differ from
  the source language. `/` on integers stays integer division
  where the target language works that way.
- Comments are kept as separate lines; a comment on the same line
  as code lands before the next statement.

## Tests

cd Translations
cargo test


## MOULD

MOULD is the eighth Translations language: a `.mould` -> IR frontend
(square-bracket syntax, `mould` shapes, manifest and capabilities
in source, type and permission validation) and an IR -> `.mould`
backend (method-less classes emitted as `mould` shapes, capabilities
detected from calls go into the in-source manifest). 14 new programs:
`mould2rust`, `mould2py`, `mould2kotlin`, `mould2node`, `mould2c`,
`mould2cpp`, `mould2ruby` and the reverse `rust2mould`, `py2mould`,
`kotlin2mould`, `node2mould`, `c2mould`, `cpp2mould`, `ruby2mould`.
56 language-to-language programs in total. C target limits
(lists/dicts/for-each) also apply to `mould2c`; `--run` for a MOULD
target calls `mouldc run`.

## Security and Windows

- Emitting to MOULD validates the IR like every other target;
  comments and control characters in strings cannot inject code
  (`\u{...}`).
- Target-language helper/builtin names (e.g. Kotlin
  `mutableListOf`, C `malloc`, Python `__import__`) are reserved:
  user variables get a `_` suffix.
- MOULD capability calls (`read_file` etc.) get helpers only for
  the Rust target; other targets fail with a clear error instead
  of a bare call. Your own `read_file` function does not add the
  `fs_read` permission to the manifest.
- `--run` forwards arguments to the MOULD target too and does not
  pass `SWAPSRV_TOKEN`/`SWAPSRV_SIGN_KEY` to the executed code.
- Windows (`x86_64-pc-windows-gnu`): builds; `--run` looks up
  `.exe` programs in absolute PATH entries, the temp binary is
  `.exe`, and the 0700/0600 code directory/file modes are
  Unix-only (on Windows protection is the random name and atomic
  creation).
