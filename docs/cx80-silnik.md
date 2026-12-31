# CX80 silnik: 8 rdzeni języków

Od wersji 0.2.0 CX80 jest **silnikiem** z ośmioma rdzeniami
języków — po jednym na każdy język ZLOM: rust, mould, python,
kotlin, node, c, cpp, ruby. Prerelease 0.1.0 zostaje migawką
poprzedniej wersji.

## Architektura

```
 rdzeń rust ───┐
 rdzeń mould ──┤
 rdzeń python ─┤
 rdzeń kotlin ─┤   wspólne AST/IR CX80      emit rdzenia docelowego
 rdzeń node ───┼─> (jedna przestrzeń   ──>  (czysta składnia języka)
 rdzeń c ──────┤    nazw, mapa składni)
 rdzeń cpp ────┤          │
 rdzeń ruby ───┘          ├─ check: strażnik zlom-ai (capability,
                          │         BLOCK, --require-ai)
                          └─ build: kanoniczny Python -> Translations
                                    -> Rust -> rustc (jeden program)
```

Każdy rdzeń to osobny moduł `Programs/cx80/src/cores/<jezyk>.rs`
z własnymi regułami składni: formy print, przypisań i definicji
funkcji, komentarze, literały (`True`/`None`, `nil`, `nullptr`...),
styl bloków, markery wykrywania swojej składni (scoring), snippet
dowodowy wypisujący 42. Rdzeń parsuje fragment do wspólnego
AST/IR, emituje AST w swojej składni i sprawdza źródło (`check`).
Parser pomieszanej składni korzysta z rejestru rdzeni: sekcje
`@jezyk` i mapa składni rozstrzygane są przez rdzenie, a moduły
pakietu parsuje rdzeń języka modułu.

Uczciwie: rdzenie to frontendy/backendy nad wspólnym IR podzbioru
Translations, nie pełne natywne runtime'y/VM każdego języka — nie
ma wbudowanego interpretera Pythona/Node ani JVM. Wykonanie to
kompilacja wspólnego AST do Rusta. Klasy/async/generyki/słowniki
poza podzbiorem to jasny błąd z linią.

Skrypty język2język Translations (56 programów par) i `translate`
zostają bez zmian — silnik korzysta z biblioteki Translations,
niczego w niej nie usuwa ani nie zastępuje.

## CLI silnika

    cx80 cores [--json]            8 rdzeni: język, rozszerzenie,
                                   parse/emit/check, wersja rdzenia
    cx80 core mould info           reguły rdzenia + snippet dowodowy
    cx80 core python check plik.py check fragmentu rdzeniem
    cx80 core ruby emit mix.cx80   pomieszany plik składnią rdzenia
    cx80 engine                    architektura silnika (alias silnik)
    cx80 engine test [--json]      self-test: każdy rdzeń parsuje
                                   snippet, emituje do 7 pozostałych,
                                   reparse, dowód 42 po zbudowaniu

Istniejące komendy (`init/check/guard/run/emit/syntax/pack/...`)
działają jak dotąd, tylko idą przez silnik.

## Osadzanie w programie Rust

Biblioteka `cx80` wystawia `Engine` (przykład:
`Programs/cx80/examples/engine.rs`, `cargo run --example engine`):

```rust
use cx80::{Engine, Language};

let mut engine = Engine::new();
engine.on_event(|e| eprintln!("etap {} ok={}", e.stage.label(), e.ok));
let program = engine.parse_mixed("x = 20\nprint[x + 22]\n", "mix.cx80")?;
let python = engine.emit(Language::Python, &program)?;
let rust = engine.translate(Language::Python, Language::Rust,
                            "x = 20 + 22\nprint(x)\n")?;
let report = engine.pipeline("x = 42\nputs x\n", Some(Language::Mould));
```

API: `cores()`, `core(lang)`, `core_named(name)`, `detect(source)`,
`parse_mixed`, `parse_as`, `check_as`, `emit`, `translate`
(rdzeń -> IR -> rdzeń), `pipeline` (parse -> check -> emit
z raportem etapów), `load_package`, `check_package`/`check_loaded`
(strażnik zlom-ai, werdykt też do hooków), `emit_package`,
`build_package`, `run_binary`, `self_test`, hooki `on_event`
(etapy i werdykt strażnika).
