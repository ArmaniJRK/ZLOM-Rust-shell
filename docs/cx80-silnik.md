# CX80 silnik: 11 rdzeni języków

Od wersji 0.2.0 CX80 jest **silnikiem** z rdzeniami języków,
od 0.3.0 z jedenastoma — rust, mould, python, kotlin, node, c,
cpp, ruby oraz go, java, php tylko w CX80. Nazwa CX80 zostaje
(marka C+x8+0); Forge 0.3.0 buduje 9 języków, CX80 0.3.0 ma
11 rdzeni w jednym silniku. Prerelease'y 0.1.0/0.2.0 zostają
migawkami poprzednich wersji.

## Architektura

```
 rdzeń rust ───┐
 rdzeń mould ──┤
 rdzeń python ─┤
 rdzeń kotlin ─┤   wspólne AST/IR CX80      emit rdzenia docelowego
 rdzeń node ───┼─> (jedna przestrzeń   ──>  (czysta składnia języka)
 rdzeń c ──────┤    nazw, mapa składni)
 rdzeń cpp ────┤          │
 rdzeń ruby ───┤          ├─ check: strażnik zlom-ai (capability,
 rdzeń go ─────┤          │
 rdzeń java ───┤          │
 rdzeń php ────┘          │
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
poza podzbiorem to jasny błąd z linią, tak samo Go goroutines/
channels/interfaces/structs, Java klasy/generyki/wątki (poza
otoczką `public class Main` z emitu) i PHP klasy/namespace/
composer. Emit go/java/php robią własne generatory kompletnych
programów (`package main`, klasa `Main`, plik `<?php`); typy
parametrów/zwracane wnioskuje IR (głównie int64/long).

Skrypty język2język Translations (56 programów par) i `translate`
zostają bez zmian — silnik korzysta z biblioteki Translations,
niczego w niej nie usuwa ani nie zastępuje.

## CLI silnika

    cx80 cores [--json]            11 rdzeni: język, rozszerzenie,
                                   parse/emit/check, wersja rdzenia
    cx80 core mould info           reguły rdzenia + snippet dowodowy
    cx80 core python check plik.py check fragmentu rdzeniem
    cx80 core ruby emit mix.cx80   pomieszany plik składnią rdzenia
    cx80 engine                    architektura silnika (alias silnik)
    cx80 engine test [--json]      self-test: każdy rdzeń parsuje
                                   snippet, emituje do 10 pozostałych
                                   (110 kierunków), reparse, dowód 42

Istniejące komendy (`init/check/guard/run/emit/syntax/pack/...`)
działają jak dotąd, tylko idą przez silnik.

## Osadzanie w programie Rust

Biblioteka `cx80` wystawia `Engine` (przykład:
`Programs/cx80/examples/engine.rs`, `cargo run --example engine`):

```rust
use cx80::{CoreLanguage, Engine};

let mut engine = Engine::new();
engine.on_event(|e| eprintln!("etap {} ok={}", e.stage.label(), e.ok));
let program = engine.parse_mixed("x = 20\nprint[x + 22]\n", "mix.cx80")?;
let python = engine.emit(CoreLanguage::Python, &program)?;
let rust = engine.translate(CoreLanguage::Python, CoreLanguage::Rust,
                            "x = 20 + 22\nprint(x)\n")?;
let go = engine.translate(CoreLanguage::Php, CoreLanguage::Go,
                          "$x = 42;\necho $x;\n")?;
let report = engine.pipeline("x = 42\nputs x\n", Some(CoreLanguage::Mould));
```

API: `cores()`, `core(CoreLanguage)`, `core_named(name)`,
`detect(source)`,
`parse_mixed`, `parse_as`, `check_as`, `emit`, `translate`
(rdzeń -> IR -> rdzeń), `pipeline` (parse -> check -> emit
z raportem etapów), `load_package`, `check_package`/`check_loaded`
(strażnik zlom-ai, werdykt też do hooków), `emit_package`,
`build_package`, `run_binary`, `self_test`, hooki `on_event`
(etapy i werdykt strażnika).
