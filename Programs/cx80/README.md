# CX80 — język x11: kuma wszystko, pisze wszystko

[English](README.en.md)

Nazwa CX80 zostaje (marka C+x8+0), ale od 0.3.0 w środku jest
**11 rdzeni** — Forge 0.3.0 buduje 9 języków, CX80 0.3.0 miesza 11
w jednym programie. CX80 to jeden program ze składnią wymieszaną
między 11 językami: **rust, mould, python, kotlin, node, c, cpp,
ruby, go, java, php**. Go/Java/PHP żyją tylko w CX80.
Składnia wymienia się między językami w jednym programie i jednej
przestrzeni nazw: zmienna ustawiona składnią Pythona jest widoczna
w następnej linii składni Rusta/MOULD/Ruby/Node, a funkcja
zdefiniowana jedną składnią jest wywoływalna inną.

```cx80
def dodaj(a, b):
    return a + b

x = 20
let y = dodaj[x, 22];
print[y]
console.log(y)
puts y
printf("C: %d\n", y)
System.out.println(y)
std::cout << y << std::endl;
fmt.Println("go:", y)
int java_y = y;
System.out.println("java: " + java_y);
echo "php: {$y}";
println!("{}", dodaj(3, 39))
```

Od 0.2.0 CX80 jest silnikiem z rdzeniami języków, od 0.3.0
**z 11 rdzeniami** (po jednym na język: `src/cores/rust.rs`,
`mould.rs`, `python.rs`, `kotlin.rs`, `node.rs`, `c.rs`, `cpp.rs`,
`ruby.rs`, `go.rs`, `java.rs`, `php.rs`): każdy rdzeń ma reguły
swojej składni, wykrywanie, parse do wspólnego AST/IR, emit
i check. `cx80 cores`, `cx80 core <jezyk> info|check|emit`,
`cx80 engine`, `cx80 engine test` (self-test: 11 rdzeni, 110
kierunków rdzeń→rdzeń z reparse, dowód 42).
Osadzanie: biblioteka `cx80`, `Engine::new()` — przykład
`examples/engine.rs`, architektura w `docs/cx80-silnik.md`.
Rdzenie to frontendy/backendy nad wspólnym IR podzbioru
Translations, nie natywne runtime'y/VM języków; go/java/php emitują
własnymi generatorami kompletne programy (`package main`, klasa
`Main`, plik `<?php`), wykonanie dalej idzie przez Rust.

Strażnikiem pakietu jest **zlom-ai** (`cx80 check` / `cx80 guard`).
Rdzeń Rust plus rdzeń MOULD obok niego (wzorzec swapsrv):
`cx80 mould check|info|emit|run plik.mould`. Zależności tylko
własne crate'y `translations` i `mould`.

**Skrypty język2język Translations zostają bez zmian**: 56 programów
par (`py2rust`, `rust2mould`, ...) oraz `translate` działają jak
dotąd. CX80 dokłada się obok nich i korzysta z biblioteki
Translations — niczego w niej nie usuwa ani nie zastępuje.

## Szybki start

    cd Programs/cx80 && cargo build --release
    cx80 init demo            # moduły 11 języków + przyklad.cx80
    cx80 check demo           # strażnik zlom-ai + mapa składni
    cx80 run demo             # jeden program: 11 linii z 42
    cx80 run demo/przyklad.cx80
    cx80 syntax demo/przyklad.cx80
    cx80 emit rust demo       # cały program czystym Rustem
    cx80 emit python demo/przyklad.cx80
    cx80 cores                # 11 rdzeni silnika
    cx80 engine test          # self-test rdzeni, dowód 42
    cx80 pack demo -o demo.cx80.rdza
    cx80 verify demo.cx80.rdza
    cx80 unpack demo.cx80.rdza

## Pakiet i plik .cx80

Pakiet to katalog z manifestem `Cx80.rdza` i modułami-fragmentami
jednego programu (kolejność z manifestu, jedna przestrzeń nazw):

    package {
        name = "demo"
        version = "0.1.0"
        capabilities = []
    }
    guard {
        ai = "optional"
        strict = false
    }
    modules = [
        { name = "rust", language = "rust", file = "src/rust.rs" },
        { name = "python", language = "python", file = "src/python.py" },
    ]

Albo jeden pomieszany plik `.cx80` — bez nagłówków (składnia miesza
się linia po linii) albo z sekcjami `@python`, `@rust`, `@mould`
itd. Sekcje i moduły dalej są jednym programem.

## Wymiana składni (podzbiór)

- print: `print(x)`, `println!(x)` / `println!("... {}", x)`,
  `console.log(x)`, `puts x`, `printf("...%d...\n", x)`,
  `System.out.println(x)` / `System.out.printf("%d%n", x)`,
  `std::cout << x << std::endl`, MOULD `print[x]`,
  Go `fmt.Println(x)` / `fmt.Printf("%d\n", x)`, PHP `echo $x;`
- przypisanie: `let x = 1;`, `let mut x: i32 = 1;`, `var x = 1`,
  `val x = 1`, `const x = 1`, samo `x = 1`, typy C/Java
  `int x = 1;` / `String s = "...";` / `boolean b = true;`,
  Go `x := 1` / `var x int = 1`, PHP `$x = 1;`
- funkcje: `fn f(a) { }`, `fn f[a] { }` (MOULD), `def f(a):` +
  wcięcia, `function f(a) { }`, `fun f(a) { }`, `def f(a) ... end`,
  C `int f(int a) { }`, Go `func f(a int) int { }`, Java
  `public static int f(int a) { }`, PHP `function f($a) { }`;
  `return` działa wszędzie, `main` to punkt wejścia
- if/while: `if x > 0 { }`, `if x > 0:` + wcięcia,
  `if x > 0 ... end`; `else` / `elif` / `else if` / `elsif`
- for: `for i in range(n)`, `for i in 0..n`, `for i in 0..=n`,
  `for (let i = 0; i < n; i++)`, `for i in [1, 2, 3]`,
  `for (const x of xs)`, Go `for i := 0; i < n; i++ { }` /
  `for warunek { }` / `for _, v := range xs { }`, Java/PHP
  `for (int i = 0; i < n; i++)` / `for ($i = 0; $i < n; $i++)`,
  PHP `foreach ($xs as $x) { }`
- nawiasy wymienne: wywołania `f(x)` i `f[x]` w każdej składni;
  bloki `{}`, wcięcia albo `end`; komentarze `#`, `//`, `/* */`;
  średniki opcjonalne
- wartości: `true/false/True/False`, `null/nil/None/nullptr`,
  `and/or/not` obok `&&/||/!`, listy `[1, 2, 3]`, Go `[]int{1, 2}`,
  Java `int[] t = {1, 2};`, PHP `$t = [1, 2];`, `a[0]`,
  `len(x)` / `x.len()` / `x.length` / `x.size()` / PHP `count($t)`,
  `xs.push(v)` / Go `xs = append(xs, v)` / PHP `$xs[] = v;`
- interpolacja: `f"...{x}"`, `"...${x}"`, `"...#{x}"`, kotlin
  `"$x"`, PHP `"{$x}"`, `println!("... {}", x)`, printf
  `%d/%s/%lld`, Go `fmt.Sprintf`, Java `String.format`, konkatenacja
  `+`, `<<` i PHP kropką `.`
- `input()` / `read_line()` czyta linię ze stdin
  (`echo dane | cx80 run program.cx80`)

Duplikat definicji funkcji w jednej przestrzeni nazw to BLOCK
w check — jasny błąd, nie ciche nadpisanie.

## Komendy

    cx80 init NAZWA [--force]
    cx80 check [sciezka] [--json] [--require-ai]   # alias sprawdz
    cx80 guard [sciezka] [--watch] [--interval SEK] [--once]
    cx80 syntax [sciezka]                          # alias skladnia
    cx80 build [sciezka] [-o katalog]              # jeden binarny program
    cx80 run [sciezka] [--force] [-- argumenty...]
    cx80 emit <jezyk> [sciezka]     # program czystą składnią języka
    cx80 translate-all <jezyk> [sciezka] -o katalog
    cx80 pack [sciezka] -o plik.cx80.rdza
    cx80 unpack plik.cx80.rdza [katalog] [--force]
    cx80 verify plik.cx80.rdza
    cx80 list [sciezka]
    cx80 languages
    cx80 mould check|info|emit|run plik.mould
    cx80 -h

`build` składa jeden binarny program w `build/` (binarka, źródło
Rusta i deskryptor `.rdza` z sumami SHA-256): pomieszana składnia
-> AST -> kanoniczny Python -> Translations -> Rust -> rustc.
`emit` wypisuje cały program w składni wybranego języka (wymiana
w drugą stronę). `syntax` pokazuje mapę: linia -> rozpoznana
składnia pochodzenia; check dołącza tę mapę do raportu i JSON.

## Strażnik zlom-ai

`check`/`guard` niczego z kodu pakietu nie wykonuje. Audyt:

- parsowanie pomieszanej składni i walidacja jednej przestrzeni
  nazw (duplikaty funkcji, nieznane zmienne/funkcje = BLOCK),
- kontrolne tłumaczenie programu na Rust przez Translations,
- skan niebezpiecznych wzorców (exec/system/eval, `rm -rf`,
  curl/wget, sieć, zapis/odczyt plików, sekrety z env) względem
  capability zadeklarowanych w manifeście
  (`fs_read`, `fs_write`, `exec`, `network`, `env`): brak
  deklaracji = BLOCK, zadeklarowana = WARN; `strict = true`
  eskaluje WARN do BLOCK,
- konsultacja znalezisk z `zlom-ai explain command` (binarka
  z `CX80_ZLOM_AI_BIN`, obok cx80, z repo `Programs/zlom-ai`
  albo z PATH); bez zlom-ai działają wbudowane wyjaśnienia
  i jawna notka,
- `--require-ai` albo `guard.ai = "required"` w manifeście:
  bez zlom-ai werdykt BLOCK (pilnuje = bez niego nie przejdzie),
- `guard --watch` audytuje po każdej zmianie plików, log
  `~/.cx80/guard.log` (0600).

Werdykty i kody wyjścia check: OK = 0, WARN = 1, BLOCK = 2.
`run` najpierw robi check; BLOCK zatrzymuje start, świadome
ominiecie to `cx80 run --force`.

## Pack

`pack` zapisuje jeden plik `.cx80.rdza` ze wszystkimi językami
naraz (manifest, moduły, `przyklad.cx80`, README; dla pliku
`.cx80` tylko on), suma SHA-256 per plik. `verify` wykrywa
podmianę/uszkodzenie, `unpack` chroni przed path traversal
i odmawia rozpakowania podmienionej paczki.

## Limity (uczciwie)

- Mieszanie na poziomie instrukcji/konstrukcji podzbioru IR
  Translations: zmienne, funkcje, if/while/for, print, listy.
  Klasy/dziedziczenie/async/generyki/domknięcia/słowniki poza
  podzbiorem = jasny błąd z linią, nie zgadywanie.
- Rozpoznawanie składni niektórych linii jest kanoniczne
  (np. `print()` traktowane jednolicie, samo `x = 1` to
  python/ruby); mapa `cx80 syntax` pokazuje, jak CX80 to zrozumiał.
- Funkcje nie widzą zmiennych globalnych (przekaż parametr);
  typy funkcji wnioskuje IR z wywołań, więc jedna funkcja dla
  int i string naraz może nie przejść kompilacji Rusta.
- `null` to wartownik stringowy `"null"` (IR nie ma None):
  print i `== null` działają, prawdziwość w if nie.
- Dzielenie `/` jak w Rust/C (całkowite dla liczb całkowitych);
  `print!`/`System.out.print` kończą linię jak pozostałe print.
- Go/Java/PHP tylko w CX80 i tylko podzbiór IR: goroutines/
  channels/interfaces/structs Go, klasy/generyki/wątki Java (poza
  otoczką `public class Main` z emitu), klasy/namespace/composer
  PHP = jasny błąd z linią. Emit go/java/php jest składniowo
  kompletny, ale typy parametrów/zwracane wnioskuje IR (głównie
  int64/long), więc program mieszający typy może wymagać ręcznej
  poprawki w wyemitowanym kodzie.
- Emit do C/C++/node itd. idzie przez Translations; konstrukcje
  spoza ich podzbioru (np. jawne `str(liczba)` do C) kończą się
  jasnym błędem emit, nie cichą podmianą.
- Skan strażnika to heurystyka wzorców tekstowych, nie sandbox;
  wyjaśnienia zlom-ai to reguły offline, nie model językowy.
  Sumy SHA-256 w pack wykrywają podmianę, ale bez klucza podpisu
  atakujący może je przeliczyć.

## Testy

    cargo test
