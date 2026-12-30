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
