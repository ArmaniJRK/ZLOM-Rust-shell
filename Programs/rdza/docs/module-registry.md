# Module Registry

Rejestr bibliotek, modułów i artefaktów (.rlib/.so/.a/.o/binarka/.rdza/
źródło) na backendzie SWAPSRV i repozytoriach RDZA.

rdza module search <tekst> [--kind rlib|dylib|staticlib|object|binary|rdza|source] [--platform P]
rdza module list [--remote]
rdza module info <nazwa>
rdza module install <nazwa[@wersja]>... [--kind K] [--platform P]
rdza module update [nazwa...]
rdza module publish <plik> --name N --version V [--kind K] [--platform P] [--key-file K] [--force]
rdza module sign <plik> --key-file K [-o podpis]
rdza module verify <plik> --signature SIG --key-file K

Serwer: SWAPSRV_URL (domyślnie http://127.0.0.1:7421), token
SWAPSRV_TOKEN. Zainstalowane moduły: ~/.rdza/modules/<nazwa>/<wersja>/
(RDZA_MODULES_DIR zmienia katalog), metadata module.rdza.
Pobranie weryfikuje SHA-256 z nagłówka serwera.

Podpisy: HMAC-SHA256 (format hmac-sha256:<hex>, zgodny z SWAPSRV,
klucz to plik z sekretem) albo Ed25519 (klucz .pem, przez openssl
pkeyutl, format ed25519:<hex>). Indeks repozytoriów RDZA nadal
weryfikuje Ed25519 jak dotąd.

# Universal FFI

Wspólna warstwa wywoływania .so: Programs/common/ffi.rs, kopia w
rdza (src/ffi.rs). Deskryptor C ABI w .rdza, typy
i32/i64/f64/bool/string/bytes/ptr/void, max 4 argumenty, f64 jako
jedyny argument albo zwrot (mieszane sygnatury: wygeneruj wrapper).

rdza ffi info <deskryptor.rdza>
rdza ffi call <deskryptor.rdza> <funkcja> [argumenty...]
rdza ffi gen <deskryptor.rdza> [--lang rust|python]

Przykład: examples/ffi/. Wywołanie obcego kodu jest unsafe z natury:
deskryptor musi odpowiadać prawdziwej sygnaturze, ładuj tylko zaufane,
podpisane biblioteki (rdza module verify).
