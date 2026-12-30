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
    modul = "swapsrv:modul@0.1.0"
}
features {
    default = ["std"]
}
Opcjonalnie bloki lib { path, crate_type } i bin { name, path }.
Domyślnie src/lib.rs i src/main.rs.

## Komendy
build, check (--emit=metadata), test (rustc --test), run, clean,
doc (rustdoc), fmt (rustfmt gdy w PATH), clippy (clippy-driver gdy
w PATH). Flagi: --release, --features a,b, --target TRIPLE,
--bin NAZWA, --compat-cargo.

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
proc-macro z rejestru, workspace'ów cargo i build-dependencies.
Natywny jest kod bez zewnętrznych crate'ów oraz zależności
path/SWAPSRV w tym środowisku.

Zależność `swapsrv:nazwa@wersja`: COLA najpierw próbuje gotowej
biblioteki `.rlib` (`?kind=rlib`) i używa jej wprost jako
`--extern`; dopiero bez niej pobiera źródło i kompiluje. ABI
`.rlib` zależy od wersji rustc — metadata artefaktu w SWAPSRV
niesie pole `rustc`.
