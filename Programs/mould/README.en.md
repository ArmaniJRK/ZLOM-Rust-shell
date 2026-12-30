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
Honest limits: subset language, no inheritance/generics/async/modules;
basic static type checks, rustc verifies the rest.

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
