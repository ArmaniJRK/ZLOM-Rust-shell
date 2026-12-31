# MOULD

Programming language of the ZLOM/RDZA environment. `.mould` files,
`mouldc` compiler translates MOULD through the shared Translations IR
to Rust and compiles it with rustc. Project manifests stay `.rdza`.

    mouldc build file.mould [-o binary] [--release]
    mouldc run file.mould [args...]
    mouldc check file.mould
    mouldc emit file.mould [-o file.rs]
    mouldc fmt file.mould [--check] [-o file.mould]
    mouldc suggest [prefix] [--file file.mould] [--json]

Types: int, float, bool, string, void, list[T], dict[K, V], class names.
Statements: let/var, if/else, while, for-in, ranges, return, break,
continue, try/catch/finally, throw. Classes with fields, `fn new[...]`
constructor, methods, static methods. Closures `|x: int| expr`.
Stdlib: print, len, math functions, string/list methods.
Integration: COLA builds main.mould, RDZA language = "mould",
ZLOM auto-runs .mould scripts.
Honest limits: subset language, no inheritance/async; generics without bounds or per-method type parameters;
basic static type checks, rustc verifies the rest.

## Modules and generics

`import geo;` loads `geo.mould`/`geo/mod.mould` next to the entry
file (only inside its directory tree); members live in the `geo.*`
namespace, `use geo.Punkt;` / `use geo.{...};` / `use geo.*;` bring
them in unqualified. Generics like `list[T]`: functions and
shapes/classes with type parameters, inference or explicit
`ident[int][42]`, type checking and monomorphization to Rust
(`ident__int`, `Pudelko__int`). Examples: `examples/generyki.mould`,
`examples/moduly/`. Details: `docs/spec.en.md`.

## Formatter and suggestions

`mouldc fmt file.mould` formats in place (4-space indent, spacing,
blank lines between definitions; comments and shebang preserved),
`--check` only verifies. The formatter is idempotent and rewrites
`permissions = [fs_read]` to the clean `permissions = fs_read`
(the parser accepts both).

`mouldc suggest [prefix] [--file file.mould] [--json]` suggests like
the ZLOM terminal: keywords, shapes and fields, capabilities, stdlib,
types and methods, did-you-mean typos and rule hints (e.g. a missing
capability declaration). In ZLOM, Tab completion and ghost text work
for `mouldc` commands and MOULD code words.

## Security and Windows

- A capability is also required for class field defaults and for
  a bare reference to a capability function (alias
  `let f = read_file;`); `use *` with your own `read_file` does
  not turn it into the builtin. Capability declarations are
  transparency, not a sandbox: source can declare `exec` itself.
- Limits: 256 modules, import depth 32, 16 MiB total module
  source, generic monomorphization up to 32 MiB.
- `mouldc build/run/repl` use a private temp directory (0700 on
  Unix), `-o` outputs refuse symlinks, the REPL has
  time/output/session limits, and `SWAPSRV_TOKEN`/
  `SWAPSRV_SIGN_KEY` are not passed to child programs.
- Windows (`x86_64-pc-windows-gnu`): builds; the temp binary is
  `.exe`, `rustc` is looked up with `.exe` in absolute PATH
  entries, 0700/0600 modes are Unix-only (on Windows the temp
  directory is protected only by its random name and atomic
  creation).
