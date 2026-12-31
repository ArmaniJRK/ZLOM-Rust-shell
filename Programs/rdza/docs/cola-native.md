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

## Zależności zewnętrzne z crates.io (bez cargo i TOML)

dependencies {
    serde = "crates:serde@^1+derive"
    serde_json = "^1"
}

Gołe wymaganie semver albo `crates:nazwa@wymaganie[+feature,...]`.
COLA pobiera indeks sparse crates.io, rozwiązuje wersje
z backtrackingiem i unifikacją features, pobiera `.crate`,
weryfikuje SHA-256 z indeksu i buduje graf przez rustc:
proc-macro jako dylib przez `--extern` (z jawnym
`--extern proc_macro` jak w cargo), implicit features
opcjonalnych zależności i słabe zależności `dep?/feat`,
build scripty zgodne
z cargo (env CARGO_*/OUT_DIR/TARGET/HOST/PROFILE/CARGO_FEATURE_*/
CARGO_CFG_*, dyrektywy cargo:rustc-cfg/link-lib/link-search/env,
rerun-if-changed, warning). Cache `~/.cola/registry`,
`COLA_REGISTRY_INDEX`/`COLA_REGISTRY_DL` dla mirrora, `--offline`
tylko z cache, proxy z HTTPS_PROXY/ALL_PROXY (też Tor SOCKS).
Cargo.toml pobranych crate'ów jest tylko czytany; projekt
użytkownika ma wyłącznie manifest .rdza, Cargo.toml nie powstaje.

Narzędzia ekosystemu: test (unit + tests/*.rs), bench
(benches/*.rs), fmt [--check] na src/tests/benches/examples,
clippy z zależnościami i flagami po `--`, doc, doctor.

## Kilka wersji tego samego crate'a

Jak w cargo: resolver trzyma jedną wersję na klasę zgodności
semver (`^1.x` w obrębie major, `^0.22.x` w obrębie minor,
`^0.0.x` tylko dokładny patch), więc niezgodne klasy
współistnieją w jednym grafie — np. `base64 0.22` (rdza,
reqwest) i `base64 0.23` (age, hyper-util) naraz. Wymagania
w tej samej klasie unifikują się do jednej wersji (features
też, per wersja), a konflikt w klasie wymusza backtracking.
Artefakty i metadane rlib są per (crate, wersja, features):
`target/cola/deps-registry/libbase64-0.22.1.rlib` i
`libbase64-0.23.1.rlib` linkują się w jeden graf bez kolizji.
Dwie wersje wprost w projekcie: przemianuj jedną, np.
`base64 = "^0.22"` i `base64_new = "crates:base64@^0.23"`.
Wersje z istniejącego `Cargo.lock` (też zdublowane) są
preferowane przez resolver.

## Dev-dependencies

dependencies {
    pomoc = "path:../pomoc"
}
dev-dependencies {
    tempfile = "^3"
    pomoc = "path:../pomoc-dev"
}

Blok `dev-dependencies` (te same specyfikacje co
`dependencies`: path/workspace/swapsrv/crates/goły semver)
budowany jest tylko dla `cola test` i `cola bench` — także
w workspace, per członek i pakiet główny. `build`, `run`,
`check`, `doc` i `clippy` dev-dependencies nie rozwiązują
ani nie budują, więc zepsuta/brakująca dev-zależność nie
blokuje builda. Zależności rejestrowe zwykłe i dev
rozwiązywane są w jednym grafie (unifikacja jak w cargo),
ale externy dev dokładane są tylko do kompilacji testów
(unit w lib, `tests/*.rs`) i benchy (`benches/*.rs`); lib
i binarki budowane są bez nich. Dev o tej samej lokalnej
nazwie co zwykła zależność nadpisuje ją w testach (np. dev
`base64 ^0.23` ponad zwykłym `^0.22`), a lib dalej linkuje
zwykłą. Dev-dependencies zależności (path i pobranych
crate'ów) są ignorowane, jak w cargo — liczą się tylko
dev-dependencies korzenia budowanego projektu. Lockfile
po `test`/`bench` zawiera też dev-zależności, po `build`
tylko zwykłe.

Limity uczciwie: target cfg oceniane uproszczonym
dopasowaniem triple'a; ta sama wersja crate'a jako zwykła
i build-dependency dzieli jeden zestaw features (cargo
buduje osobne jednostki); przykłady (`examples/`) nie mają
osobnej komendy budowania, więc dev-dependencies ich nie
obsługują.

## Bez cargo: testy, cele, feature, Cargo.toml

`cola test` jak w cargo: unit testy lib i każdej binarki,
testy integracyjne `tests/*.rs` i `tests/*/main.rs`, doctesty
(rustdoc --test), przykłady kompilowane (`examples/*.rs`,
`examples/*/main.rs`). Selektory `--lib --bins --bin NAZWA
--tests --test NAZWA --doc --examples --example NAZWA
--benches --bench NAZWA --all-targets --no-run
--no-fail-fast`, filtr pozycyjny i argumenty harness po `--`
(np. `cola test --lib filtr -- --nocapture`). Nieznana flaga
to błąd, nie delegacja do cargo. Testy widzą
`CARGO_BIN_EXE_<binarka>` dla każdej binarki projektu.
Autodiscovery binarek `src/bin/*.rs` i `src/bin/*/main.rs`
(Translations: translate + 56 programów), budowanych
równolegle (`COLA_JOBS`). `cola run --bin NAZWA` /
`--example NAZWA`, `cola build --examples/--all-targets`.

Feature jak w cargo: blok `features` z wartościami (inne
feature, `dep:nazwa`, `crate/feature`), `--features a,b`,
`--all-features`, `--no-default-features`; literówka
w `--features` to błąd. Zależności `optional` budowane tylko
gdy feature je włącza.

Projekt tylko z `Cargo.toml` też buduje COLA native: manifest
czytany natywnie ([package]/[lib]/[[bin]]/[dependencies]/
[dev-dependencies]/[features]/[workspace], wersja/path/
features/default-features/optional/package-rename), bez
delegacji do cargo. Zależności git i per-target
(`[target.'cfg(...)'.dependencies]`) nie są obsługiwane.

Toolchain: `rust-toolchain.toml` w górę od katalogu projektu
wybiera `~/.rustup/toolchains/<kanał>-*/bin/rustc` (też
rustfmt/rustdoc/clippy-driver), jak rustup, ale bez cargo
i bez shima; `COLA_RUSTC` nadpisuje. Fingerprint cache
zawiera wersję rustc, manifest, build.rs i stampy artefaktów
zależności — zmiana toolchaina nie daje już E0786 ze starego
.rlib. Artefakty rejestru crates.io mają cache ze stampem
(rustc/features/target/profil/checksuma), więc powtórny
`cola test` nie kompiluje całego grafu od zera.

Korzeń repo ma workspace `Cargo.rdza` ze wszystkimi
projektami: `cola test` / `cola build` / gołe `cola`
z korzenia idą po członkach; `cola run -p rdza --bin cola`.
