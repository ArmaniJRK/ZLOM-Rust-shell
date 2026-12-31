# MOULD

Język programowania środowiska ZLOM/RDZA. Pliki `.mould`, kompilator
`mouldc` tłumaczy MOULD przez wspólne IR Translations na Rust i kompiluje
rustc-em. Manifesty projektu dalej są `.rdza` (Cola.rdza/Cargo.rdza).

## Użycie

    mouldc build plik.mould [-o binarka] [--release]
    mouldc run plik.mould [argumenty...]
    mouldc check plik.mould
    mouldc emit plik.mould [-o plik.rs]
    mouldc fmt plik.mould [--check] [-o plik.mould]
    mouldc suggest [prefiks] [--file plik.mould] [--json]

## Składnia

    fn suma[xs: list[int]] -> int {
        let s: int = 0;
        for x in xs { s += x; }
        return s;
    }
    fn main[] {
        print[suma[[20, 22]]];
        let f = |v: int| v * 2;
        print[f[21]];
    }

Typy: `int`, `float`, `bool`, `string`, `void`, `list[T]`, `dict[K, V]`,
nazwy klas. Instrukcje: `let`/`var`, `if/else`, `while`, `for x in ...`,
zakres `0..5`, `return`, `break`, `continue`, `try/catch/finally`, `throw`.
Klasy z polami, konstruktorem `fn new[...]`, metodami i `static fn`.
Domknięcia `|x: int| wyrażenie` albo `|x| { ... }`.
Stdlib: `print`, `len`, `abs`, `sqrt`, `floor`, `ceil`, `round`, `pow`,
`min`, `max`, `int`, `float`, `str`, metody stringów i list
(`upper`, `lower`, `trim`, `split`, `join`, `contains`, `append`/`push`,
`pop`, `sort`, `reverse`, `map`, `filter`, ...).
Komentarze `#` i `//`, shebang dozwolony. Skrypty bez `fn main`
działają z poziomu głównego.

Pełna specyfikacja: `docs/spec.md`. Przykłady: `examples/`.

## Integracja

- COLA: entrypoint `main.mould` budowany automatycznie (`cola build/run`).
- RDZA: pakiet `language = "mould"` albo entrypoint `.mould`.
- ZLOM: `./skrypt.mould` i `skrypt.mould` uruchamiane automatycznie.

## Limity (uczciwie)

Podzbiór, nie pełny język: brak dziedziczenia, interfejsów, async,
makr i FFI w składni; generyki bez ograniczeń (bounds) i bez osobnych
parametrów typu metod.
Analiza typów podstawowa (typy deklarowane, literały, arność funkcji,
nieznane funkcje); resztę weryfikuje rustc na wygenerowanym kodzie.
Nazwy metod stdlib (np. `get`, `len`) są zarezerwowane dla metod IR.

## Sygnatura MOULD: kształty i zgoda w kodzie

Blok `mould` definiuje kształt danych; kompilator formuje go w struct
Rusta (i klasy języków docelowych IR), generuje konstruktor z pól
i sprawdza konstrukcję w czasie kompilacji (liczba i typy pól):

    mould Punkt { x: int; y: int; }
    let p = Punkt[20, 22];

Uprawnienia deklaruje się w kodzie, jak zgoda w komunikatorze:
bez deklaracji wywołanie jest błędem kompilacji, sandbox COLA/ZLOM
egzekwuje resztę w runtime:

    capabilities fs_read, exec;
    @capability[network]
    fn main[] { print[read_file["/etc/hosts"]]; }

Manifest `.rdza` może być częścią źródła:

    manifest {
        name = "app"
        version = "0.1.0"
        permissions = fs_read
    }

Funkcje capability: `read_file` (fs_read), `write_file` (fs_write),
`exec_cmd` (exec), `net_fetch` (network), `env_get` (env).

## Moduły i generyki

    import geo;
    use geo.suma;
    fn ident[T][x: T] -> T { return x; }
    mould Pudelko[T] { wartosc: T; }
    fn main[] {
        let punkt = geo.Punkt[20, 22];
        print[suma[punkt.x, punkt.y]];
        let pudelko: Pudelko[int] = Pudelko[42];
        print[ident[pudelko.wartosc]];
    }

`import geo;` ładuje `geo.mould`/`geo/mod.mould` obok pliku głównego
(tylko z jego drzewa katalogów), członkowie są w przestrzeni nazw
`geo.*`; `use geo.Punkt;` / `use geo.{...};` / `use geo.*;` wnoszą
ich bez kwalifikatora. Generyki jak `list[T]`: funkcje i kształty/
klasy z parametrami typu, wnioskowanie albo jawne `ident[int][42]`,
sprawdzanie typów i monomorfizacja do Rusta (`ident__int`,
`Pudelko__int`). Przykłady: `examples/generyki.mould`,
`examples/moduly/`. Szczegóły: `docs/spec.md`.

## Formatter i podpowiedzi

`mouldc fmt plik.mould` formatuje źródło w miejscu (wcięcia 4 spacje,
odstępy, puste linie między definicjami; komentarze i shebang zostają),
`--check` tylko sprawdza. Formatter jest idempotentny i zamienia
`permissions = [fs_read]` na czystą formę `permissions = fs_read`
(parser przyjmuje obie).

`mouldc suggest [prefiks] [--file plik.mould] [--json]` podpowiada jak
terminal ZLOM: słowa kluczowe, kształty i ich pola, capability, stdlib,
typy i metody, literówki did-you-mean oraz wskazówki reguł (np.
brakująca deklaracja capability). W ZLOM-ie Tab i duch podpowiedzi
działają dla komend `mouldc` i słów kodu MOULD (`mouldc suggest prnt`
proponuje `print`).

## Bezpieczeństwo i Windows

- Capability jest wymagana też dla domyślnej wartości pola klasy
  i samej referencji do funkcji capability (alias `let f =
  read_file;`); `use *` z własną funkcją `read_file` nie zamienia
  jej w builtin. Deklaracje capability to przejrzystość, nie
  sandbox: źródło może zadeklarować `exec` samo.
- Limity: 256 modułów, głębokość importów 32, łącznie 16 MiB
  źródeł modułów, monomorfizacja generyków do 32 MiB.
- `mouldc build/run/repl` używają prywatnego katalogu
  tymczasowego (0700 na Unix), wyjścia `-o` odrzucają symlinki,
  REPL ma limit czasu/wyjścia/sesji, a `SWAPSRV_TOKEN`/
  `SWAPSRV_SIGN_KEY` nie przechodzą do programów potomnych.
- Windows (`x86_64-pc-windows-gnu`): kompiluje się; binarka
  tymczasowa ma `.exe`, `rustc` szukany jest z `.exe` w absolutnych
  wpisach PATH, prawa 0700/0600 są uniksowe (na Windows katalog
  tymczasowy chroni tylko losowa nazwa i atomowe utworzenie).
