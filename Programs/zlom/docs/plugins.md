# Pluginy ZLOM — Plugin API 2.0

ZLOM ma dwa rodzaje wtyczek:

- **legacy** `~/.zlom/plugins/*.zlom` — skrypty powłoki wykonywane przy
  starcie (aliasy, funkcje, zmienne), pełne prawa użytkownika,
- **pluginy API 2.0** — katalogi `~/.zlom/plugins/<nazwa>/` z manifestem
  `plugin.rdza`, ładowane dynamicznie na żądanie, bez restartu powłoki.

## Komendy

    plugin list
    plugin search [zapytanie]
    plugin info <nazwa>
    plugin install <katalog> [--force]
    plugin install <nazwa>[@wersja] [--force]
    plugin publish <nazwa> [--version W] [--force]
    plugin enable <nazwa>
    plugin disable <nazwa>
    plugin run <nazwa> [--trust-native] [argumenty...]

Plugin może zadeklarować własne komendy powłoki (`commands` w manifeście);
wywołanie takiej komendy ładuje plugin dynamicznie. `ZLOM_NO_PLUGINS=1`
wyłącza oba rodzaje wtyczek.

## Manifest plugin.rdza

    plugin {
        name = "witaj"
        version = "0.1.0"
        api = "2.0"
        kind = "python"
        entry = "witaj.py"
        description = "Przykładowy plugin"
        commands = ["witaj"]
        sandbox = "limits"
        timeout = 10
        permissions {
            fs_read = ["~/docs"]
            fs_write = []
            network = false
            exec = false
            env = ["MOJ_TOKEN"]
        }
    }

- `api`: wersjonowanie API. Host obsługuje 2.x; inny major (1.x, 3.x)
  jest odrzucany przy instalacji i ładowaniu.
- `kind`: `python` (python3 + shim `zlom_plugin`), `rust` albo `process`
  (binarka mówiąca protokołem), `native` (biblioteka .so przez dlopen).
- `entry`: ścieżka względna wewnątrz katalogu pluginu; `../` odrzucane.
- `sandbox`: `full | limits | off`, per plugin (patrz Izolacja).
- `timeout`: sekundy 1..3600, domyślnie 30; po czasie grupa procesów
  pluginu dostaje SIGTERM/SIGKILL, status 124.

Instalacja kopiuje katalog do `~/.zlom/plugins/<nazwa>` (0700/0600,
binarki 0700), odrzuca symlinki i paczki powyżej 512 plików / 64 MiB.
Manifest musi być zaufany jak plik startowy (właściciel, brak zapisu
dla grupy/innych), inaczej plugin jest pomijany z ostrzeżeniem.

## Protokół (python / rust / process)

JSON-RPC 2.0 po stdio, jedna wiadomość = jedna linia JSON. Host wysyła:

    {"jsonrpc":"2.0","id":1,"method":"plugin.run",
     "params":{"api":"2.0","args":["..."],"cwd":"/bieżący/katalog"}}

Plugin odpowiada wynikiem albo błędem:

    {"jsonrpc":"2.0","id":1,"result":{"status":0,"output":"tekst"}}
    {"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"..."}}

W trakcie działania plugin może wołać metody hosta (osobne id):

- `host.log {message}` — komunikat na stderr powłoki,
- `host.env {name}` — wartość zmiennej, tylko z `permissions.env`,
- `host.fs.read {path}` — treść pliku, tylko pod prefiksami `fs_read`,
- `host.fs.write {path, content}` — zapis, tylko pod `fs_write`,
- `host.exec {argv}` — uruchomienie komendy, tylko przy `exec = true`;
  opcjonalna allowlista `exec_allow = ["echo", "/usr/bin/git"]`
  w permissions (pusta = dowolny program, zalecana niepusta).
  Czyste środowisko, limity argv i wyjścia 256 KiB/strumień,
  timeout zabija grupę procesów. host.fs.read/write: ścieżki
  kanoniczne, O_NOFOLLOW, zapis atomowy 0600, limit 1 MiB,
  prefiksy bezwzględne albo ~/ (nie / ani ~).
  zwraca `{status, output}`.

Brak uprawnienia = błąd JSON-RPC -32001. Ścieżki host.fs są
kanonizowane, więc symlink ani `../` nie wyprowadzi poza zadeklarowany
prefiks.

Python: host ustawia `PYTHONPATH` na shim `zlom_plugin`
(`~/.zlom/plugin-api/zlom_plugin.py`):

    import zlom_plugin

    @zlom_plugin.command
    def run(args, host):
        host.log("start")
        return (0, "witaj!")

    zlom_plugin.main()

Rust: binarka czyta linię `plugin.run` ze stdin i odpowiada jedną
linią JSON (przykład: `examples/plugins/witaj-rust/`).

## Uprawnienia

`permissions` deklaruje: `fs_read`, `fs_write` (prefiksy ścieżek dla
host.fs.*), `network`, `network_hosts` (allowlista hostów, np.
`["example.com", "*.example.org"]`, dla `host.net.check`),
`exec` + `exec_allow`, `env` (dodatkowe zmienne poza białą
listą PATH/HOME/TERM/LANG; środowisko procesu jest czyszczone).
Każda wtyczka ma własne uprawnienia z własnego manifestu.

Limity per plugin — blok `limits` w manifeście:

    limits {
        cpu_secs = 3        # 0 = timeout + 5 s
        memory_mb = 128     # domyślnie 512
        max_output_kb = 64  # przycięcie wyjścia pluginu
    }

CPU/RAM egzekwuje setrlimit w procesie pluginu (też przy
sandbox=full), czas — timeout manifestu (grupa procesów ginie),
wyjście — cap z komunikatem na stderr.

Uczciwy limit: uprawnienia egzekwuje host API i czyszczenie
środowiska. W trybie `limits`/`off` plugin to osobny proces tego
samego użytkownika i może sam sięgnąć po pliki lub sieć poza host
API. Pełną izolację daje `sandbox = "full"`.

## Izolacja (sandbox per plugin)

- `full`: bubblewrap — katalog pluginu read-only pod `/plugin`,
  system read-only, tmpfs `/tmp`, zadeklarowane `fs_read`/`fs_write`
  montowane pod swoimi ścieżkami, sieć tylko przy `network = true`.
  Brak `bwrap` albo błąd startu = jasny błąd 126, nigdy ciche
  obniżenie do `limits`. W Termuxie/Androidzie bwrap zwykle
  niedostępny — wybierz świadomie `limits`.
- `limits`: limity zasobów (CPU, pamięć, pliki, fd), timeout,
  czyste środowisko. Bez izolacji plików i sieci.
- `off`: jawny brak piaskownicy (timeout i czyste środowisko
  nadal obowiązują).

## Plugin native (.so)

`kind = "native"` ładuje bibliotekę dlopen w osobnym procesie
pomocniczym (`zlom plugin-native-helper`), z limitami CPU/RAM/czasu
i — przy `sandbox = "full"` — bubblewrap (sieć tylko przy
`network = true`). Symbole:

    const char *zlom_plugin_api(void);            // np. "2.0"
    int zlom_plugin_run(const char *request_json,
                        char *out, size_t cap);   // status, tekst w out

Wymagane jest jawne zaufanie: `native_trust = true` w manifeście
ORAZ flaga `--trust-native` przy `plugin run`. Ładowanie w proces
powłoki tylko za `--trust-native-inprocess` i `sandbox = "off"`
(bez izolacji i egzekwowania uprawnień). Przykład:
`examples/plugins/witaj-native/`.

## Podpis i integralność paczki

    plugin sign <katalog> [--key plik-klucza]
    plugin verify <katalog|nazwa> [--key plik-klucza]
    plugin install <katalog> [--key plik-klucza] [--require-signature]

`plugin sign` pisze `plugin.integrity.rdza`: SHA-256 każdego pliku
paczki i — z kluczem (`--key` albo `ZLOM_PLUGIN_SIGN_KEY`) —
podpis HMAC-SHA256. Instalacja weryfikuje integralność przed
kopiowaniem: zmieniony, brakujący albo dodatkowy plik, symlink
i zły podpis odrzucają paczkę; podpisana paczka bez klucza też.
To samo przy instalacji z rejestru SWAPSRV (przed zerowaniem
`native_trust`).

## Rejestr przez SWAPSRV

Plugin mieszka w SWAPSRV jako moduł `plugin-<nazwa>`, artefakt
kind `rdza-package`: jeden plik .rdza (bundle) z blokiem
`plugin_bundle { name, version, api, kind, description }` i blokami
`file { path, mode, encoding = "base64", content }` dla manifestu
i każdego pliku pluginu. `plugin publish <nazwa>` buduje bundle
z zainstalowanego pluginu i wysyła `swapsrv put` (token i zgoda
na upload po stronie serwera jak zwykle); `plugin search
[zapytanie]` listuje paczki z `swapsrv list` (najnowsza wersja
każdej nazwy, znacznik zainstalowanych); `plugin install
<nazwa>[@wersja]` pobiera bundle (`swapsrv get`, klient weryfikuje
SHA-256 artefaktu), waliduje manifest i ścieżki (bez `../`,
duplikatów i przekroczenia limitów) i instaluje tą samą drogą co
katalog lokalny. Goła nazwa bez istniejącej ścieżki znaczy rejestr;
`--from-swapsrv` wymusza rejestr. `native_trust` z bundle jest
zawsze zerowane — zaufanie do native podejmuje tylko użytkownik
lokalnie. Podpis w metadata SWAPSRV nie jest weryfikowany
kryptograficznie: rejestr to źródło kodu, któremu ufasz.
Adres/token: `SWAPSRV_URL`/`SWAPSRV_TOKEN`; binarka swapsrv
z PATH, bundlowana `Programs/swapsrv` albo `ZLOM_SWAPSRV_BIN`.
Samo native .so: `plugin publish <nazwa> --native-so [--platform P]`
i `plugin fetch <nazwa> [wersja] [--platform P]` (artefakt dylib).

## Przykłady

    plugin install examples/plugins/witaj-python
    plugin run witaj Armani
    witaj Armani

    cd examples/plugins/witaj-rust && rustc -O main.rs -o witaj-rust
    plugin install examples/plugins/witaj-rust
    plugin run witaj-rust Armani
