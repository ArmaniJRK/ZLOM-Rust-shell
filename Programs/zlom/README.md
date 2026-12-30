# ZLOM — powłoka w Rust

ZLOM 0.5.0 to powłoka w stylu bash/sh w całości w Rust, zero
zależności zewnętrznych poza własnym crate'em `Translations`
z tego repozytorium. Sygnały, grupy procesów i termios idą przez
własne FFI, buduje się offline (Linux, Termux).

Funkcje: job control (Ctrl-C/Ctrl-Z, jobs/bg/fg), edytor linii
z podpowiedziami z historii i podświetlaniem składni, motywy
promptu, Ctrl-R, funkcje, pętle, if/case, tablice i tablice
asocjacyjne, coproc, extglob, podstawianie komend i arytmetyka,
heredoki, wtyczki `~/.zlom/plugins`, config `~/.zlom/config.rdza`
w formacie .rdza, TUI (`tui`: historia/pliki/zadania), i18n PL/EN,
sandbox dla skryptów, audyt komend, strażnik destrukcyjnych komend.

Auto-tłumaczenie: plik obcego języka (`./skrypt.py`, `.rb`, `.js`,
`.kt`, `.c`, `.cpp`, obcy shebang) tłumaczy się automatycznie
na Rust przez Translations i uruchamia. Wyłączenie:
`ZLOM_NO_AUTOTRANSLATE=1`.

Transport: builtin `tor on|off|status` ustawia proxy SOCKS5
komendom potomnym. Builtiny `rdza`, `cola` i `swapsrv` znajdują
bundlowane programy z `Programs/`.

Budowanie i testy:

    cargo test
    cargo build --release
    ./target/release/zlom

Szczegóły i limity: root README repozytorium. English:
[README.en.md](README.en.md).
