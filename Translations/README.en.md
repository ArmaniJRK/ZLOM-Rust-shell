# Translations — code translators in every direction

Bidirectional translators between **Rust, Python, Kotlin,
JavaScript (Node.js), C, C++ and Ruby**, written entirely in Rust,
zero external dependencies. Programs can use them as a library and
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
- `src/lib.rs` — library API, `src/main.rs` — the `translate` CLI.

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

## Honest limits of v0.1.0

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
