# Programs/common

Wspólne konwencje programów z `Programs/` i `Translations/`.

`platform.rs` — kanoniczna deklaracja obsługiwanych platform.
Każdy program trzyma identyczną kopię w `src/platform.rs`
(zlom, rdza/cola, swapsrv, Translations), bo crate'y budują się
niezależnie, także w Termuxie bez workspace. Zmiana platform
zaczyna się tutaj i kopiuje do programów.

Platformy: `android-arm`, `android-arm64` (= aarch64),
`termux-arm`, `termux-aarch64`, `linux-x86_64` (= amd64),
`linux-i386` (= i686). Aliasy parsuje `Platform::parse`.
