# COLA native builder

COLA wypiera cargo i TOML w tym środowisku: projekt z manifestem
`Cola.rdza`/`Cargo.rdza` (blok `package`) buduje natywnie przez
rustc, bez `Cargo.toml`. Cargo.toml powstaje tylko przy
`cola build --compat-cargo` (legacy opt-in, delegacja do cargo).

## Manifest
package {
    name = "app"
    version = "0.1.0"
    edition = "2021"
}
dependencies {
    pomoc = "path:../pomoc"
    modul = "swapsrv:modul@^1.2"
}
features {
    default = ["std"]
}
Opcjonalnie bloki lib { path, crate_type } i bin { name, path }.
Domyślnie src/lib.rs i src/main.rs.

## Komendy
build, check (--emit=metadata), test (rustc --test), run, clean,
doc (rustdoc), fmt (rustfmt gdy w PATH), clippy (clippy-driver gdy
w PATH), doctor. Flagi: --release, --features a,b, --target TRIPLE,
--bin NAZWA, --compat-cargo, --offline.

## Semver ze SWAPSRV
`swapsrv:nazwa@wymaganie`: `^1.2`, `~1.2.3`, `>=1,<2`, `=1.2.3`,
`1.x`, `*`, `latest`; gołe pełne `x.y.z` = dokładna wersja (jak
dotąd), gołe `1`/`1.2` = caret jak w cargo. COLA pobiera listę
wersji `GET /module/<nazwa>` i wybiera najwyższą spełniającą
wymaganie (prerelease tylko gdy wymaganie go wymienia); lockfile
zapisuje rozwiązaną wersję. `--offline` rozwiązuje tylko z cache
`target/cola/deps/<nazwa>-<wersja>`; niedostępny SWAPSRV przy
trafieniu w cache daje ostrzeżenie i budowę z cache.

## Workspace (podstawowy)
Korzeń z blokiem `workspace { members = ["app", "pomoc"] }`
(opcjonalnie `exclude = [...]`, opcjonalnie własny pakiet główny).
build/check/test/clean/doc/fmt/clippy idą po członkach w kolejności
zależności; `-p NAZWA` wybiera jednego, `--workspace`/`--all`
wszystkich (domyślnie też), `--exclude NAZWA` pomija. Zależność
członka: `workspace:pomoc@^0.2` albo `path:../pomoc@^0.2`
(wymaganie sprawdzane). Korzeń pisze wspólny `cola.lock.rdza`.
Bez wspólnego target/profili/dziedziczenia pól — każdy członek ma
własny manifest i `target/cola`. Przykład: examples/native/.

## cola doctor
`cola doctor [--offline]`: rustc (wymagany; ostrzeżenie gdy <1.85,
bo edition2024), cargo/rustfmt/clippy-driver/rustdoc/make/cc,
zainstalowane targety rustc, manifest/workspace projektu,
osiągalność SWAPSRV. `[ok]/[warn]/[FAIL]`, kod wyjścia 1 tylko
przy FAIL.

## cola doc
Rustdoc na lib i binarkach, z `--extern` zależności (chyba że
`--no-deps`), `--crate-version`, opcjonalnie
`--document-private-items` i `--open`; `target/cola/doc/index.html`
jest stroną startową z listą crate'ów, wersji i zależności
(workspace: wspólny indeks wszystkich członków).

## Jak działa
Zależności path budowane rekurencyjnie do rlib, --extern do binarki.
Zależności swapsrv: pobranie artefaktu GET /module/<nazwa>/<wersja>
z SWAPSRV_URL (token SWAPSRV_TOKEN), kompilacja jako rlib.
Cache przyrostowy fingerprint w target/cola/fingerprints, lockfile
cola.lock.rdza. build.rs kompilowany i uruchamiany z czystym env
i timeoutem 60 s, cargo:rustc-cfg honorowane.
APK: natywnie rustc --target aarch64-linux-android daje .so;
pakowanie APK wymaga narzędzi Android (aapt2/apksigner) albo
dotychczasowego `cola apk` przez cargo-apk.

## Limity uczciwie
Brak ekosystemu crates.io: zależności rejestrowe cargo (serde,
reqwest itd.) nie rozwiązują się natywnie, programy repo z takimi
zależnościami dalej buduje cargo albo --compat-cargo. Brak
proc-macro z rejestru, pełnych workspace'ów cargo (wspólny
target/profile/dziedziczenie) i build-dependencies.
Natywny jest kod bez zewnętrznych crate'ów oraz zależności
path/SWAPSRV w tym środowisku.

Zależność `swapsrv:nazwa@wersja`: COLA najpierw próbuje gotowej
biblioteki `.rlib` (`?kind=rlib`) i używa jej wprost jako
`--extern`; dopiero bez niej pobiera źródło i kompiluje. ABI
`.rlib` zależy od wersji rustc — metadata artefaktu w SWAPSRV
niesie pole `rustc`.
