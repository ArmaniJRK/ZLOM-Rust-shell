# Programs/common

Wspólne konwencje programów z `Programs/` i `Translations/`.

`platform.rs` — kanoniczna deklaracja obsługiwanych platform.
Każdy program trzyma identyczną kopię w `src/platform.rs`
(zlom, rdza/cola, swapsrv, Translations), bo crate'y budują się
niezależnie, także w Termuxie bez workspace. Zmiana platform
zaczyna się tutaj i kopiuje do programów.

Platformy: `android-arm`, `android-arm64` (= aarch64),
`termux-arm`, `termux-aarch64`, `linux-x86_64` (= amd64),
`linux-i386` (= i686) oraz przygotowane (compile-only)
`windows-x86_64` (= win64), `macos-aarch64` (= macos-arm64),
`macos-x86_64` (= darwin). Aliasy parsuje `Platform::parse`.
Uwaga: kopie w rdza/swapsrv/Translations wymagają tej samej
aktualizacji (windows/macos) przy najbliższej zmianie tych
programów; zlom ma kopię zsynchronizowaną z tą kanoniczną.

`swapsrv_autostart.rs` — autostart lokalnego SWAPSRV przy starcie
programów ekosystemu i klient indexu programów/modułów. Każdy
program trzyma identyczną kopię w `src/swapsrv_autostart.rs`
(zlom, cx80, rdza/cola, mouldc, translate, zlom-ai,
zlom-edit/proc/db/dev/usb, swapsrv). Zmiana zaczyna się tutaj
i kopiuje do programów. Wyłączenie: `SWAPSRV_AUTOSTART=0`.
