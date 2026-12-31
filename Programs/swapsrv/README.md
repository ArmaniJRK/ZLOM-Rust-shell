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

Podzbiór HTTP/1.1 bez TLS i bez keep-alive; podpis HMAC weryfikowany
przy `signing_key`, inaczej pole metadata. Liczniki szybkości/transferu
są w pamięci (restart zeruje), quota liczona z metadata `owner` jest
trwała. Testy: `cargo test` (lista/info/pobranie, auth, publikacja
dwukierunkowa, 409/--force, checksum, audit, replikacja, limity).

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

## Gotowe artefakty Rust

SWAPSRV przechowuje nie tylko źródła i moduły, także gotowe
biblioteki i binarki. Rodzaje (`kind`): `source`, `rlib` (.rlib),
`dylib` (.so), `staticlib` (.a), `object` (.o), `binary`,
`rdza-package` (paczka .rdza). Kilka rodzajów może współistnieć
pod jedną nazwą i wersją; metadata per artefakt w
`modules/<nazwa>/<wersja>/meta/<plik>.rdza`: kind, platform, arch,
rustc, abi, executable, sha256, signature. Serwer waliduje magic
bytes (ar dla .rlib/.a, ELF dla .so/.o/binarki, tekst .rdza dla
paczki) i trzyma pliki 0644 — bit wykonywalności ustawia klient
tylko na życzenie (`--executable`).

    swapsrv put libwitaj.rlib --name witaj --version 1.0.0 \
        --platform linux-x86_64 --arch x86_64 --abi gnu
    swapsrv list --kind rlib --platform linux-x86_64
    swapsrv get witaj 1.0.0 --kind rlib --platform linux-x86_64
    swapsrv get witaj 1.0.0 --kind binary --executable

Uwaga: ABI .rlib zależy od wersji rustc (metadata `rustc`,
klient dopisuje ją automatycznie przy put .rlib); COLA używa
gotowego .rlib wprost jako `--extern`, RDZA instaluje binarkę
przez `rdza install swapsrv:nazwa@wersja`, ZLOM publikuje/pobiera
native .so pluginów (`plugin publish|fetch`) i artefakty sesji
(`session publish|fetch`, rdza-package).

## Replikacja między serwerami

Dwa serwery SWAPSRV synchronizują moduły/artefakty przez manifest
`GET /replication/manifest` (format .rdza: nazwa, wersja, plik,
rozmiar, SHA-256, metadata kind/platform/arch/rustc/abi/executable/
signature/owner). Pull pobiera brakujące artefakty dokładnym
`GET /module/<nazwa>/<wersja>/<plik>`, push wysyła lokalne przez PUT
z zachowaniem dokładnej nazwy pliku. SHA-256 weryfikowany przed
zapisem (manifest + nagłówek odpowiedzi), identyczne artefakty
pomijane, inna zawartość pod tą samą nazwą/wersją/plikiem to konflikt
— nadpisuje tylko `--force`. Zapis atomowy, pliki 0644, metadata
per artefakt zachowywane.

    swapsrv replicate pull --server http://127.0.0.1:7422 --root modules
    swapsrv replicate push --server http://127.0.0.1:7422 --root modules
    swapsrv replicate sync --server http://127.0.0.1:7422 --root modules
    swapsrv replicate pull --name witaj --dry-run   # tylko podgląd

Token: `SWAPSRV_TOKEN` albo `--token`. Push wymaga na zdalnym
serwerze `upload = true` i tokenu użytkownika z prawem publikacji
(albo starego wspólnego tokenu). Wyłączenie manifestu:
`replication = false` w bloku `server {}`. Kod wyjścia 2 przy
konfliktach/błędach pojedynczych artefaktów (reszta się synchronizuje).
Brak usuwania: replikacja nigdy nie kasuje artefaktów po drugiej stronie.
Uwaga: pull/push to 1 zapytanie manifestu + 1 na artefakt, więc
`rate_per_minute` użytkownika replikacji musi to pomieścić.

## Użytkownicy i limity per użytkownik

Poza starym wspólnym `token` serwer przyjmuje konta użytkowników
z własnymi tokenami, prawem publikacji i limitami. Blok `limits {}`
to wartości domyślne dla wszystkich (też wspólnego tokenu i anonima
na localhost), pola w `user {}` je nadpisują. Brak pola = bez limitu.

    server {
        bind = "127.0.0.1:7421"
        root = "modules"
        upload = true
        replication = true
    }
    limits {
        rate_per_minute = 120
        transfer_bytes_per_minute = 104857600
        max_artifact_bytes = 67108864
        quota_bytes = 1073741824
    }
    user {
        name = "alice"
        token = "dlugi-sekret-alice"
        upload = true
        rate_per_minute = 30
        quota_bytes = 10485760
    }
    user {
        name = "bob"
        token = "dlugi-sekret-boba"
        # upload domyślnie false: tylko pobieranie/replikacja pull
    }

- `rate_per_minute` — zapytania/min (przesuwne okno 60 s), ponad
  limit `429` + `Retry-After`. Zapytania bez poprawnego tokenu liczone
  per IP, gdy ustawiony jest domyślny limit.
- `transfer_bytes_per_minute` — suma bajtów pobrań+publikacji/min,
  ponad limit `429` + `Retry-After`.
- `max_artifact_bytes` — rozmiar pojedynczego artefaktu przy PUT
  i GET, ponad limit `413`.
- `quota_bytes` — suma bajtów artefaktów użytkownika (metadata
  `owner` zapisywana przy publikacji, zachowywana w replikacji),
  ponad limit `507`. Nadpisanie własnego pliku `--force` nie podwaja
  zużycia; quota sprawdzana pod zamkiem publikacji.
- Publikacja wymaga globalnego `upload = true` ORAZ `upload = true`
  użytkownika (wspólny token ma prawo publikacji jak dotąd).
  Audit log zapisuje użytkownika przy publish/download/limitach.

## Bezpieczeństwo i Windows

- Moduł należy do pierwszego publikującego (`owner`): inny
  użytkownik nie nadpisze go `--force` ani nie dopisze artefaktu;
  wspólny token działa jak administrator.
- Podpis `X-Signature` wiąże moduł, wersję i treść
  (`artifact_signature`); `require_signature = true` bez
  `signing_key` jest błędem configu. Nieznane klucze configu też.
- Treść PUT jest czytana dopiero po autoryzacji; nagłówki HTTP
  są parsowane ściśle (CRLF, bez duplikatów singletonów).
- Windows (`x86_64-pc-windows-gnu`): kompiluje się; prawa plików
  0600/0700 i `O_NOFOLLOW` są uniksowe — na Windows ochrona przed
  symlinkami opiera się na sprawdzeniu `symlink_metadata` przed
  zapisem (słabsza, możliwy wyścig TOCTOU), a klient `--run`
  szuka programów z `.exe` w absolutnych wpisach PATH.

## Autostart i index programów/modułów (0.2.0)

Serwer uruchamia się sam przy starcie któregokolwiek programu
ekosystemu (zlom, cx80, rdza, cola, mouldc, translate, zlom-ai,
zlom-edit/proc/db/dev/usb): wspólny moduł `swapsrv_autostart`
robi health-check 127.0.0.1:7421 (krótki timeout) i przy braku
serwera startuje daemon w tle pod lockiem (pid/log w
`~/.swapsrv/`, bind tylko localhost domyślnie). Porażka to
ostrzeżenie, program działa dalej; pomijane przy `-h`/`--version`
i w testach. Wyłączenie: `SWAPSRV_AUTOSTART=0` albo
`swapsrv autostart off` (`autostart = false` w configu).
Komendy: `swapsrv autostart status|on|off`, `swapsrv ensure`
(idempotentne), `swapsrv stop` (tylko własny daemon z pidfile,
weryfikacja procesu). SWAPSRV sam siebie nie autostartuje.
Autostart działa, gdy binarka swapsrv jest w PATH/obok programu.

Index do współdzielenia: `swapsrv index [--json]
[--capability X] [--search TEKST] [--format rdza]`, HTTP
`GET /index` (JSON/.rdza, filtry) i `GET /health` na localhost.
Index: programy ekosystemu z wersjami, wrappery z
`Programs/wrappers/*.rdza` (capabilities, publish/subscribe,
autonomous; katalog: `--wrappers`, config `wrappers`,
`SWAPSRV_WRAPPERS`) i opublikowane moduły (kind/platforma/
SHA-256/rozmiar), cache odświeżany po zmianie. Odczyt lokalny
bez tokenu tylko z loopback; publikacja dalej token + zgoda.
Index bez sekretów i ścieżek domowych, lokalny — nie publiczny
rejestr. Korzystają: `zlom wrapper discover`, `cx80 index`,
audyt zlom-ai. Daemon żyje do `swapsrv stop`/restartu; na
Termuxie Android może ubić proces w tle.
