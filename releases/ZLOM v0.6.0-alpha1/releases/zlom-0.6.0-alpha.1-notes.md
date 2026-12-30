# ZLOM 0.6.0-alpha.1 — notatki prerelease

PL: Pierwsze prerelease całego ekosystemu ZLOM. Powłoka ZLOM
0.6.0-alpha.1 (składnia i zgodność z bash, trap dla wszystkich
sygnałów, błędy z linią i kolumną, deskryptory {fd}, mux z wieloma
klientami i udostępnianiem sesji tokenem, schowek OSC 52, mysz SGR,
motyw Atom One Dark, bezpieczne wtyczki Plugin API 2.0, cross-platform
Linux/Termux testowane, Windows/macOS przygotowane), RDZA 0.7.0
(menedżer pakietów, repozytoria, autopsy/meth, module registry,
Universal FFI), COLA (natywny builder bez cargo i TOML, resolver
crates.io, proc-macro, build scripty zgodne z cargo, APK, Chimera,
Maltego), SWAPSRV (dwukierunkowy serwer modułów i artefaktów,
replikacja, audyt nikto/burp własnego serwera), Translations 0.4.0
(8 języków, 56 programów język2język, wspólny IR) i MOULD 0.1.1
(własny język, nawiasy kwadratowe, kształty mould, capability w
kodzie, mouldc fmt/suggest). Rdzeń Rust i rdzeń MOULD obok siebie w
każdej aplikacji, transport Tor/HTTPS, pliki wyjściowe .rdza, -h i
man we wszystkich 62 programach. Prerelease: API i formaty mogą się
jeszcze zmienić, repozytoria RDZA to placeholdery, CI wyłączone z
braku minut GitLaba.

EN: First prerelease of the whole ZLOM ecosystem. ZLOM shell
0.6.0-alpha.1 (bash syntax conformance, trap for all signals,
line/column errors, {fd} descriptors, mux with many clients and
token-shared sessions, OSC 52 clipboard, SGR mouse, Atom One Dark
theme, secure Plugin API 2.0, Linux/Termux tested, Windows/macOS
prepared), RDZA 0.7.0 package manager, COLA native builder without
cargo/TOML (crates.io resolver, proc-macros, cargo-compatible build
scripts, APK, Chimera, Maltego), SWAPSRV bidirectional module and
artifact server, Translations 0.4.0 (8 languages, 56 pair programs,
shared IR) and MOULD 0.1.1 language (square brackets, mould shapes,
capabilities in code, mouldc fmt/suggest). Rust and MOULD cores side
by side in every app, Tor/HTTPS transport, .rdza outputs, -h and man
in all 62 programs. Prerelease: APIs and formats may still change,
RDZA repositories are placeholders, CI disabled for lack of GitLab
minutes.

Instalacja / install:
  tar xzf zlom-0.6.0-alpha.1-linux-x86_64.tar.gz
  cd zlom-0.6.0-alpha.1-linux-x86_64 && ./install.sh
