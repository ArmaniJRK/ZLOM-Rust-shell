# COLA — backend budowania w miejscu cargo i make

`cola` ma takie same komendy jak cargo i make. Komendy cargo
(build --release/--target/--features/-p, check, test, run, bench,
doc, fmt, clippy, add, remove, update, search, publish, install,
init, new, fetch, tree, metadata, package, login/logout, help
<KOMENDA>, version) deleguje do prawdziwego cargo z tymi samymi
argumentami i kodem wyjścia; zewnętrzne podkomendy cargo też
przechodzą. `cola publish` wymaga `--yes` (albo `--dry-run`), bo
publikacja jest nieodwracalna; `--yes` jest zdejmowane przed
delegacją. Komendy make: samo `cola` to cel domyślny,
`cola <CEL>...`, `-j N`, `-C KATALOG`, `-f PLIK`, `VAR=wartość`
działają przez make albo deskryptor Cola.rdza. APK w Rust:
`cola apk build|check|install|run` przez cargo-apk, skrót
`cola build --apk`.

Priorytet komend wspólnych (build/check/test/clean/install/package):
flagi cargo idą do cargo; bez flag wygrywa deskryptor Cola.rdza,
potem Cargo.toml, potem cele Makefile. Akcje tylko deskryptora
(deps/configure/rebuild) zawsze używają deskryptora.

Postawienie w miejscu cargo: `alias cargo=cola` w ZLOM-ie/bashu albo
skopiuj `scripts/cargo` do PATH przed prawdziwym cargo
(`cola --install-alias` wypisuje instrukcję). Wrapper znajduje
prawdziwe cargo dalej w PATH i ustawia COLA_REAL_CARGO, więc
delegacja się nie zapętla. Uczciwie: COLA deleguje do
cargo/make/rustc, nie reimplementuje ich wnętrzności, a komendy
cargo wymagają zainstalowanego cargo.

Deskryptor, akcje i bezpieczeństwo: patrz docs/cola.md (EN) oraz
README. Moduły: cola chimera (Chimera CI), cola maltego export.

Rdzeń Rust i automatyczne tłumaczenia są podłączone: binarka
cola (src/bin/cola.rs) i biblioteka (src/lib.rs, moduły cola,
auto_translate, descriptor, format) są w Rust; Cargo.toml zależy
od Translations (path ../../Translations). Obcy entrypoint
(main.py/.rb/.js/.kt/.c/.cpp) przy cola build|run|test|check
tłumaczy się automatycznie na Rust i kompiluje przed buildem;
rdza install robi to samo dla pakietów aplikacji.
