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
  `src/cli.rs` — shared language-to-language CLI, `src/bin/` — 42 programs.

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
- `break`/`continue` (Ruby: `next`), comments.

Types are inferred simply (i64/f64/String/bool): emitting to
Rust/C/C++/Kotlin adds annotations and `let mut`/`var` where a
variable is reassigned; emitting to dynamic languages strips types.
Parameters of unknown type get the integer type.

## Language-to-language programs

Besides `translate`, the crate builds 42 separate programs, one per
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

## Honest limits of v0.2.0

- Only the subset above. No classes/OOP, imports and modules,
  async, pointers and memory management, macros, arrays/lists
  and dictionaries, indexing, method calls (beyond known prints
  and `to_string`/`str` conversions), closures, exceptions, generics.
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
