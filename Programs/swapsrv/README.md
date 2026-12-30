# SWAPSRV — serwer modułów/bibliotek

SWAPSRV udostępnia moduły i biblioteki z katalogu przez port TCP,
żeby inny program mógł je pobrać albo wysłać własne. Rdzeń Rust,
zero zależności poza własnym crate'em Translations z tego repo.
Deskryptor usługi: `Programs/SWAPSRV.arm21`.

Serwer jest **dwukierunkowy**: drugi program publikuje swój moduł
(`swapsrv put`), serwer weryfikuje SHA-256 i podpis, nie nadpisuje
po cichu i zapisuje audit log. Domyślnie bind tylko localhost;
publikowanie wymaga tokenu i jawnej zgody w configu.

## Uruchomienie

    cd Programs/swapsrv && cargo build --release
    ./target/release/swapsrv serve --config swapsrv.rdza
    ./target/release/swapsrv serve --token SEKRET --allow-upload

Config `swapsrv.rdza` (format .rdza):

    server {
        bind = "127.0.0.1:7421"
        root = "modules"
        token = ""
        upload = false
        audit_log = "swapsrv-audit.log"
    }

Katalog modułów: `modules/<nazwa>/<wersja>/<plik>`, opcjonalnie
`module.rdza` z blokiem `module { description, signature, language }`.

## Klient

    swapsrv list
    swapsrv info <nazwa>
    swapsrv get <nazwa> [wersja] [-o PLIK] [--translate]
    swapsrv put <plik> --name NAZWA --version WERSJA [--force]
                [--signature PODPIS] [--keep-extension]

Adres: `SWAPSRV_URL`, `~/.swapsrv/config.rdza`
(`client { url = "http://127.0.0.1:7421" }`), domyślnie
`http://127.0.0.1:7421`. Token: `SWAPSRV_TOKEN`.

Protokół to podzbiór HTTP/1.1: `GET /` lista, `GET /module/<nazwa>`
metadata JSON, `GET /module/<nazwa>/<wersja>` artefakt z nagłówkami
`X-Sha256` i `X-Signature`, `PUT /module/<nazwa>/<wersja>/<plik>`
publikacja z nagłówkami `X-Sha256`, `X-Signature`, `X-Force`.

## Zasady

- Publikowanie: token + `upload = true` albo `--allow-upload`.
  Bez zgody serwer jest read-only (403), bez tokenu 401.
- Brak cichego nadpisywania: istniejąca wersja daje 409,
  `--force` wymusza. Zły SHA-256 daje 400.
- Audit log: publish/download/auth-fail z czasem unix.
- **Rozszerzenie .rdza**: pliki po wyjściu z rdza albo cola
  i moduły SWAPSRV domyślnie dostają rozszerzenie `.rdza`
  (oryginalna nazwa w metadata `original_name`). Opt-out:
  `--keep-extension` albo `RDZA_KEEP_EXTENSION=1`. Plików
  wykonywalnych bez rozszerzenia i plików źródłowych nie ruszamy.
- LAN/Tor: bind na localhost; onion wystawiasz zewnętrznym torem
  (`HiddenServicePort 80 127.0.0.1:7421`), zapisy zawsze z tokenem.
  HTTPS przez reverse proxy albo tunel; sam serwer mówi HTTP.

## Integracja z programami w Programs/

| Program | Integracja |
|---|---|
| ZLOM | builtin `swapsrv` (PATH albo bundlowana binarka), `SWAPSRV_URL`/`SWAPSRV_TOKEN`, `tor on` ustawia proxy SOCKS5 |
| RDZA | rejestr: `rdza repo add swapsrv http://127.0.0.1:7421`, instalacja `swapsrv get`, publikacja pakietu `swapsrv put`, artefakty domyślnie `.rdza` |
| COLA | akcje `publish`/`fetch` w Cola.rdza wołają `swapsrv put/get`, artefakty po buildzie domyślnie `.rdza` |
| Translations | metadata `language`, `swapsrv get --translate` tłumaczy obcy moduł (py/rb/js/kt/c/cpp) na Rust |

Snippety: `integration/rdza-repo.rdza`, `integration/cola-publish.rdza`,
`integration/zlom-config.rdza`. Wspólne konwencje configu:
`Programs/SWAPSRV.arm21`, `~/.swapsrv/config.rdza`,
env `SWAPSRV_URL`/`SWAPSRV_TOKEN`.

## Limity

Podzbiór HTTP/1.1 bez TLS i bez keep-alive, jeden artefakt na wersję,
podpis to pole metadata (weryfikacja Ed25519 po stronie RDZA keyring),
brak limitów szybkości. Testy: `cargo test` (lista/info/pobranie,
auth, publikacja dwukierunkowa, 409/--force, checksum, audit).

## Bezpieczeństwo
Zobacz docs/audit.md. Token wymagany poza localhost, upload tylko z tokenem i zgodą, podpis HMAC-SHA256 przy signing_key, transport HTTP tylko localhost/Tor/TLS proxy.

## Audyt własnego serwera: nikto i burp

Tylko własny serwer. Domyślnie localhost; cel spoza localhost wymaga
`--i-own-this-server` i `audit { own_server = true }` w
`~/.swapsrv/config.rdza`.

    swapsrv nikto [URL] [--i-own-this-server]
    swapsrv burp [--bind 127.0.0.1:8080] [--server ADRES] [--log PLIK]

`nikto` sprawdza nagłówki bezpieczeństwa, metody HTTP, ujawnianie
wersji, niebezpieczne ścieżki i traversal, upload bez tokenu oraz TLS,
z rekomendacjami; kod wyjścia 2 przy FAIL. `burp` to proxy-audyt
własnego ruchu: przekazuje zapytania do SWAPSRV/rejestru, loguje
metodę, ścieżkę, status i czas, tokeny redaguje.
