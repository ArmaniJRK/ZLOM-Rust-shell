# MOULD language specification 0.1
Program: functions, classes, top-level statements; fn main is the entry
point. Types: int, float, bool, string, void, list[T], dict[K, V],
class names. Expressions: literals, lists, dicts, indexing, fields,
calls, methods, closures, ranges, if-expressions, operators.
Classes: fields, fn new constructor, methods, static methods, no
inheritance. Errors carry line/column; static checks cover duplicates,
arity, unknown functions and declared-vs-literal type mismatch.

Brackets are square: `fn main[] { }`, `print[x]`, `Punkt[20, 22]`.
`[a, b]` is a list, `[a]` grouping, `[a,]` a one-element list.
Legacy `()` is accepted, `mouldc fmt` converts it to `[]`.

## File modules
`import geo;` loads `geo.mould` (or `geo/mod.mould`) relative to the
importing file, only inside the entry file's directory tree;
`import geo.punkt as p;` loads `geo/punkt.mould` or
`geo/punkt/mod.mould`. Module members (fn, class, mould, `let`
constants) live in a namespace: `geo.Punkt[20, 22]`, `geo.suma[1, 2]`,
type `geo.Punkt`, constant `geo.BAZA`, static method
`geo.Mat.podwoj[21]`. `use geo.Punkt;`,
`use geo.{Punkt, suma as dodaj};` and `use geo.*;` bring members in
unqualified (colliding with a local definition or another `use` is an
error; the qualifier keeps working). Modules may import further
modules relative to their own directory; import cycles and missing
files/members are compile errors. A module may only contain
definitions and immutable `let` constants (evaluated on access), no
top-level statements. Capabilities declared in a module apply to the
whole program. A bare source string has no directory, so `import` is
an error there; the API has file and in-memory module variants.

## Generics
Type parameters in square brackets, like `list[T]`:
`fn ident[T][x: T] -> T { return x; }`,
`mould Pudelko[T] { wartosc: T; }`, `mould Para[A, B] { ... }`, also
`class`. Types: `Pudelko[int]`, `list[T]`, `dict[string, T]`, nested
`Pudelko[list[int]]`, qualified `geo.Pudelko[int]`. Calls and
constructions infer type arguments from arguments (`ident[42]`,
`Pudelko[42]`) or take explicit ones (`ident[int][42]`,
`Pudelko[int][42]`, `geo.ident[int][42]`). Checked at compile time:
type-argument arity, inference conflicts (`para[1, "x"]` for
`para[T][a: T, b: T]`), argument compatibility with substituted
parameter/field types, `let` annotations, return types, unknown
types. Used instances are monomorphized before the IR (`ident__int`,
`Pudelko__int`, `geo__ident__int`); unused templates are dropped and
a 512-instance limit guards against polymorphic recursion. Methods of
a generic shape use its type parameters; per-method type parameters
and bounds are not supported yet — operations on `T` are verified by
rustc per instance. The Translations MOULD backend emits the
monomorphized form.
