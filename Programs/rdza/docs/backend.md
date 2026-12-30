# Backendy budowania RDZA — jak zrobić własny

Backend budowania mówi RDZA, jak zbudować, przetestować, zainstalować
i wyczyścić projekt. Zarejestrowane backendy:

    rdza backend list
    # cola, cargo, cmake, make, script, npm, gradle, python

Wykrywanie jest automatyczne po pliku znacznika (`Cargo.toml`,
`CMakeLists.txt`, `Makefile`, `build.sh`, `package.json`, pliki
Gradle, `pyproject.toml`/`setup.py`/`requirements.txt`, deskryptor
`Cola.rdza` ma pierwszeństwo). Ręczny wybór:
`rdza build --system <backend>`, albo w manifeście `rdza.rdza`:

    build {
        system = "script"
    }

Akcje wspólnie: `rdza backend run <build|test|install|clean>
[--system BACKEND] [--dir KATALOG]`, wykrywanie:
`rdza backend detect [--dir KATALOG]`.

## Sposób 1: deskryptor, bez kodu (jak COLA)

W katalogu projektu połóż `Cola.rdza` z blokami akcji i krokami:

    dependencies {
        tools = ["sh"]
        libraries = []
    }

    build {
        step {
            program = "sh"
            args = ["build.sh"]
        }
    }

    test {
        step {
            program = "sh"
            args = ["test.sh"]
        }
    }

Działa od razu: `rdza build`, `cola test|install|clean`.
Krok może mieć `cwd` (musi zostać w projekcie) i blok `env`.
`dependencies.tools` są sprawdzane przed startem, `libraries`
sprawdza pkg-config. Pełny przykład:
`examples/backend-przyklad/`.

## Sposób 2: backend script

Projekt z `build.sh` jest wykrywany automatycznie jako backend
`script`: akcje to `build.sh`, `test.sh`, `install.sh`, `clean.sh`
(brak `test.sh`/`install.sh` to jasny błąd, brak `clean.sh` to
puste czyszczenie). Dobry, gdy narzędzie nie ma własnego formatu.

## Sposób 3: moduł Rust

Szybki start:

    rdza backend new ninja
    # tworzy ninja-backend/ z Cola.rdza, src/ninja.rs,
    # README i skryptami build/test/install/clean.sh

Albo skopiuj szablon `src/backend_template.rs` (oznaczony TODO,
niezarejestrowany). Kontrakt to trait `BuildBackend`
w `src/backend.rs`:

```rust
pub trait BuildBackend {
    fn name(&self) -> &'static str;
    fn detect(&self, root: &Path) -> bool; // plik znacznika
    fn build(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn test(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn install(&self, root: &Path, extra: &[String]) -> Result<(), String>;
    fn clean(&self, root: &Path) -> Result<(), String>;
}
```

Kroki:

1. Moduł w `Programs/rdza/src/<nazwa>.rs`, implementacja traitu;
   komendy przez `crate::build::execute(program, args, root)`.
2. `mod <nazwa>;` w `src/main.rs`.
3. Rejestracja w `backend::registry()` (kolejność = priorytet
   wykrywania) oraz nazwa i automatyczne wykrywanie
   w `build::detect_backend` (dla `--system <nazwa>`).
4. Testy: wykrywanie na katalogu tymczasowym i budowanie
   przykładowego projektu, wzór w `src/backend.rs`.

Brak standardowej akcji (np. install w Gradle) zwracaj jako jasny
błąd, nie udawaj sukcesu.

## Bezpieczeństwo

- Kroki działają w katalogu projektu, bez pośrednictwa powłoki;
  argumenty przekazuj jako listę, nie sklejaj stringów komend.
- `cwd` kroku COLA nie może wyjść poza projekt (sprawdzane,
  także przez symlinki).
- Deskryptor i skrypty to wykonywalna recepta, nie sandbox:
  uruchamiaj tylko zaufane projekty, instalacja wymaga zgody
  użytkownika jak przy pakietach.
- Backend nie instaluje pakietów systemowych; brak narzędzia to
  błąd z nazwą narzędzia.
