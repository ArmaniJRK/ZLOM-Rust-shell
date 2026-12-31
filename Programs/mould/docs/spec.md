# Specyfikacja języka MOULD 0.1

## Program
Program to lista funkcji, klas i instrukcji poziomu głównego.
`fn main[]` jest punktem wejścia; bez niego instrukcje poziomu
głównego tworzą program. Manifest projektu: `.rdza`.

## Typy
int (i64), float (f64), bool, string, void, list[T], dict[K, V],
nazwa klasy. Deklaracje opcjonalne, inferencja z wartości.

## Wyrażenia
Literały liczbowe/tekstowe/bool, listy `[1, 2]`, słowniki `{"a": 1}`,
indeksowanie, pola, wywołania, metody, domknięcia, zakres `a..b`,
wyrażenie warunkowe `if c { a } else { b }`, operatory arytmetyczne,
porównania, `&&`/`||`/`!` oraz `and`/`or`/`not`.

## Klasy
    class Licznik {
        wartosc: int;
        fn new[start: int] { self.wartosc = start; }
        fn pokaz[] -> int { return self.wartosc; }
        static fn zero[] -> int { return 0; }
    }
Konstrukcja: `Licznik[41]`. Bez dziedziczenia.

## Błędy
Błędy składni z linią i kolumną. Analiza statyczna: duplikaty funkcji,
arność, nieznane funkcje, niezgodność typu deklarowanego z literałem.

## Kształty mould
`mould Nazwa { pole: typ; ... }` definiuje kształt danych formowany
w struct/klasę języka docelowego, z generowanym konstruktorem
i sprawdzaniem konstrukcji (arność, typy literałów) w kompilacji.
Metody dozwolone jak w klasie.

## Capability i manifest w źródle
`capabilities a, b;`, `@capability(a)` przed funkcją albo
`manifest { name = "..."; version = "..."; permissions = a }`.
Wywołania read_file/write_file/exec_cmd/net_fetch/env_get bez
zadeklarowanej capability są błędem kompilacji.

Nawiasy są kwadratowe: `fn main[] { }`, `print[x]`, `Punkt[20, 22]`.
`[a, b]` to lista, `[a]` grupowanie, `[a,]` lista jednoelementowa.
Stara forma `()` jest przyjmowana, `mouldc fmt` zamienia ją na `[]`.

## Moduły plikowe
`import geo;` ładuje `geo.mould` (albo `geo/mod.mould`) względem
katalogu pliku importującego, tylko z drzewa katalogu pliku głównego;
`import geo.punkt as p;` ładuje `geo/punkt.mould` albo
`geo/punkt/mod.mould`. Członkowie modułu (fn, class, mould, stałe
`let`) są w przestrzeni nazw: `geo.Punkt[20, 22]`, `geo.suma[1, 2]`,
typ `geo.Punkt`, stała `geo.BAZA`, metoda statyczna `geo.Mat.podwoj[21]`.
`use geo.Punkt;`, `use geo.{Punkt, suma as dodaj};` i `use geo.*;`
wnoszą członków bez kwalifikatora (kolizja z definicją lokalną albo
innym `use` jest błędem; kwalifikator działa dalej). Moduł może
importować kolejne moduły względnie do swojego katalogu; cykle
importów i brak pliku/członka są błędami kompilacji. W module
dozwolone są tylko definicje i stałe `let` (niemutowalne, ewaluowane
przy dostępie), bez instrukcji najwyższego poziomu. Capability
zadeklarowane w module obowiązują cały program. Sam string źródła
bez pliku nie ma katalogu: `import` jest wtedy błędem; API ma
warianty plikowe i z modułami w pamięci.

## Generyki
Parametry typu w nawiasach kwadratowych, jak `list[T]`:
`fn ident[T][x: T] -> T { return x; }`,
`mould Pudelko[T] { wartosc: T; }`, `mould Para[A, B] { ... }`,
też `class`. Typy: `Pudelko[int]`, `list[T]`, `dict[string, T]`,
zagnieżdżone `Pudelko[list[int]]`, kwalifikowane `geo.Pudelko[int]`.
Wywołanie/konstrukcja wnioskują argumenty typu z argumentów
(`ident[42]`, `Pudelko[42]`) albo biorą jawne (`ident[int][42]`,
`Pudelko[int][42]`, `geo.ident[int][42]`). Sprawdzane w kompilacji:
arność argumentów typu, konflikty wnioskowania (`para[1, "x"]` dla
`para[T][a: T, b: T]`), zgodność argumentów z podstawionymi typami
parametrów/pól, adnotacje `let`, typy zwracane, nieznane typy.
Kompilator monomorfizuje użyte instancje przed IR (`ident__int`,
`Pudelko__int`, `geo__ident__int`); nieużyte szablony znikają, limit
512 instancji chroni przed rekurencją polimorficzną. Metody
generycznego kształtu używają jego parametrów typu; osobne parametry
typu metody i ograniczenia (bounds) nie są jeszcze obsługiwane —
operacje na `T` weryfikuje rustc osobno dla każdej instancji.
Backend MOULD w Translations emituje formę zmonomorfizowaną.
