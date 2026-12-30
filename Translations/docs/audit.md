# Audyt bezpieczeństwa Translations — 2026-12-30

Zakres: biblioteka (frontendy Python/Ruby/brace, parser wyrażeń,
emittery 7 języków), CLI `translate`, 42 programy język2język,
`--run`, `scripts/install.sh`. Metoda: przegląd kodu + sondy
uruchamiane na binarkach debug (głębokie zagnieżdżenie, wstrzyknięcia
przez stringi/komentarze/nazwy, symlink/FIFO/urządzenie, argumenty
spoza UTF-8). Wszystkie znaleziska poniżej naprawione w tym samym
przejściu; regresje w `tests/security.rs` i testach `src/cli.rs`.

## Naprawione

### Panic / DoS na złośliwym wejściu
- **Stack overflow (abort, exit 134)** na głęboko zagnieżdżonych
  nawiasach, łańcuchu operatorów `1+1+...`, `not not ...`, zagnieżdżonych
  blokach `if { if { ...` i długim łańcuchu `elif`. Parser rekurencyjny
  nie miał limitu głębokości, a łańcuch operatorów/postfiksów budował
  głębokie drzewo bez rekurencji (emitter i Drop IR chodzą po nim
  rekurencyjnie). Teraz: `MAX_DEPTH = 48` na zagnieżdżenie
  wyrażeń/instrukcji (guard w parserze i frontendach, subparser
  interpolacji dziedziczy głębokość), limit łańcucha operatorów
  i postfiksów, walidacja głębokości IR przed emisją (też dla
  ręcznie budowanego IR przez `generate()`).
- **Czas wykładniczy w wnioskowaniu typów**: `expr_type` liczyło
  typ poddrzewa wielokrotnie, więc łańcuch ~50 operatorów zawieszał
  emitter (2^50 wywołań). Typy poddrzew liczone raz.
- **Brak limitów rozmiaru**: źródło czytane w całości bez limitu
  (plik i stdin — `/dev/zero` zawieszał CLI). Teraz
  `MAX_SOURCE_BYTES = 2 MiB`, `MAX_TOKENS = 200 000`,
  `MAX_OUTPUT_BYTES = 16 MiB`, identyfikator ≤ 256 znaków,
  literał liczbowy ≤ 128 znaków.
- **Panic na argumencie spoza UTF-8** (`std::env::args()`).
  Teraz `args_os` w `translate` i programach język2język;
  nie-UTF8 nazwa pliku działa jako ścieżka.
- **`print!` panikował przy zamkniętej rurze** (EPIPE). Zapis na
  stdout idzie przez `write_all`, EPIPE kończy cicho kodem 0.
- Niedomknięty komentarz blokowy `/*` był cicho akceptowany —
  teraz jasny błąd, jak przy niedomkniętym stringu.

### Wstrzyknięcie kodu przez generowany kod
- **Tekst interpolacji wstrzykiwał wyrażenia**: JS `` `a {evil()} ${x}` ``
  dawał Python `f"a {evil()} {x}"`; Ruby `"#{x} ${evil()}"` dawał
  JS template z `${evil()}`. Escapowanie jest teraz kontekstowe:
  f-string i Rust `format!` podwajają klamry literalne, template
  literal escapuje `` ` `` i `${`, Kotlin każdy `$`, Ruby `#{`/`#$`/`#@`.
- **Format-string w C**: `print("%s %n")` dawał `printf("%s %n\n")`
  bez argumentów. Tekst trafiający do formatu `printf` podwaja `%`.
- **Komentarz wychodził poza komentarz**: `\r` albo U+2028 w treści
  komentarza kończyły linię komentarza w części języków docelowych
  (reszta stawała się kodem). Komentarze są czyszczone ze znaków
  sterujących, separatorów linii i bidi-override (Trojan Source);
  te same znaki w stringach są kodowane escape'em właściwym dla
  języka (`\u{...}` Rust, oktal C/C++, `\xHH`/`\uHHHH` reszta),
  a escape'y źródłowe `\xHH`/`\uHHHH`/`\u{...}` są dekodowane przed
  emisją, żeby nie omijały escapowania.
- **Identyfikatory**: zmienna `fn`/`let`/`class` dawała niepoprawny
  kod w języku docelowym (`let fn`), `$g`/`a$b` przechodziły surowe,
  `std::x` trafiało do Pythona. Teraz słowa kluczowe języka
  docelowego i nazwy wbudowane używane przez emitter dostają
  sufiks `_` (deterministycznie: definicja i użycia zgodne),
  `$` → `_dollar_`, `::` tylko w Rust/C++, funkcja `main`
  przemianowana w celach klamrowych.
- **Ręcznie budowane IR** (`generate()`): operator, nazwa zmiennej,
  metoda i literał liczbowy były emitowane surowe. Walidacja IR
  przed emisją: allowlista operatorów/metod, kształt
  identyfikatorów i literałów, głębokość i liczba węzłów.

### `--run`
- Katalog tymczasowy miał przewidywalną nazwę (`pid` + czas) i był
  tworzony z prawami domyślnymi, dopiero potem `chmod 0700` (okno
  0755). Teraz losowa nazwa z `/dev/urandom`, tworzenie atomowo
  z prawami 0700, plik kodu `create_new` + 0600, kasowanie w `Drop`.
- Programy (`python3`, `cc`, ...) rozwiązywane z PATH z pominięciem
  wpisów względnych/pustych — podstawiona w katalogu roboczym
  binarka nie uruchomi się przy `--run` (też automatycznym z ZLOM-a),
  gdy PATH zawiera `.`. Komendy nadal bez shella (argv), argumenty
  programu po `--` idą jako argv, skompilowana binarka wołana
  ścieżką bezwzględną z katalogu 0700.
- `--` bez `--run` cicho ignorowało argumenty — teraz błąd użycia (2).

### Ścieżki i prawa plików
- `-o` podążało za symlinkiem (nadpisywało cel podstawionego linku)
  i zawieszało się na FIFO. Teraz `-o` odmawia symlinka
  (też `O_NOFOLLOW` przeciw wyścigowi), FIFO i urządzeń; nowy plik
  ma prawa 0600, istniejący zwykły plik jest obcinany jak dotąd.
  Jawna ścieżka użytkownika (`../`) nadal dozwolona — chronimy
  przed podstawieniem, nie przed użytkownikiem.
- Plik wejściowy musi być zwykłym plikiem (FIFO/`/dev/zero`
  odrzucane od razu zamiast zawieszenia), rozmiar sprawdzany
  przed czytaniem i w trakcie (stdin też z limitem).
- Komunikaty błędów czyszczone z sekwencji sterujących terminala
  (nazwa pliku/opcja z ESC nie wstrzyknie ANSI do terminala).
- `install.sh`: jawna lista 43 binarek zamiast globa `*2*`
  (podstawiony plik w `target/release` nie zostanie zainstalowany),
  źródło nie może być symlinkiem, symlink w katalogu docelowym
  usuwany przed kopiowaniem, prawa 755.

## Świadomie bez zmian / granice
- `--run` wykonuje przetłumaczony kod z prawami użytkownika —
  to nie jest sandbox. Niezaufane źródło z `--run` jest jak
  uruchomienie go wprost; automatyczne uruchamianie w ZLOM-ie
  dziedziczy to ryzyko.
- Limity (2 MiB źródła, 48 zagnieżdżenia / 128 operatorów w łańcuchu) mogą odrzucić
  skrajnie duży, ale poprawny program spoza obsługiwanego podzbioru;
  błąd jest jasny, z nazwą limitu.
- Escape'y źródłowe są normalizowane wspólnym dekoderem
  (`\a \b \f \v \e \x \u`); w językach, gdzie dany escape jest
  tożsamościowy (np. `\e` w JS), znaczenie może się zmienić.
- Komentarze tracą znaki sterujące/separatory (zamieniane na spacje).

## Weryfikacja
`cargo test` (w tym `tests/security.rs`), sondy regresji na
binarkach: głębokie nawiasy/łańcuch/`elif` → błąd zamiast abortu,
wstrzyknięcia f-string/template/printf → escapowane, symlink `-o`
i FIFO → odmowa, argument spoza UTF-8 → bez paniki.
