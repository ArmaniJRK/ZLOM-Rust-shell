# meth-smoke

Aplikacja testowa modułu meth w zlom-ai. Syntetyczny ELF64
(ET_DYN, PT_GNU_STACK bez X, PT_GNU_RELRO, sekcje .text
o niskiej entropii, .symtab, .strtab) powstaje dopiero
w kopii roboczej — binarka nie leży w repo.

`zlom-ai test app meth-smoke` analizuje go przez
`zlom-ai test meth`: metadata parsowane, hardening OK,
`.symtab` zgłoszone jako WARN (strip na release), brak
ostrzeżeń o entropii i PIE. Gdy dostępna jest RDZA,
używana jest droga `rdza meth analyze --json`, inaczej
wbudowany parser — raport mówi, której użyto.

Meth to tylko metadata i heurystyki, bez sygnatur payloadów.
