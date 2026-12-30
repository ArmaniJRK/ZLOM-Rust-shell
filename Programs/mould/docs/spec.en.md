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
