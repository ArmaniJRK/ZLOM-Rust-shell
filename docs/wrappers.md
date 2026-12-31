# Wrappery modułów: autonomiczne programy przez SWAPSRV

Każdy program ekosystemu ZLOM (`zlom-edit`, `zlom-proc`, `zlom-db`,
`zlom-dev`, `zlom-ai`, `zlom-usb` i kolejne) może działać jako
autonomiczny moduł: wrapper w `zlom` uruchamia go z manifestu,
rejestruje w SWAPSRV, wysyła heartbeat i wymienia wiadomości IPC.
Moduł nie musi wiedzieć o wrapperze — dostaje zmienne środowiska,
a protokół to zwykłe artefakty SWAPSRV (put/get), więc każdy program
może go zaimplementować sam, także przez CLI `swapsrv`.

Implementacja: `Programs/zlom/src/wrapper.rs` (zero zależności),
manifesty: `Programs/wrappers/<nazwa>.rdza`.

## Komendy

```sh
zlom wrapper list [--json]              # moduły, binarka, status, pid
zlom wrapper run <moduł>                # start autonomiczny w tle
zlom wrapper run <moduł> --foreground   # nadzorca: heartbeat + restart
zlom wrapper run <moduł> -- <argumenty> # argumenty dla programu
zlom wrapper status [<moduł>] [--json]
zlom wrapper stop <moduł> [--force]     # SIGTERM, --force dokłada SIGKILL
zlom wrapper restart <moduł>
zlom wrapper discover [--json]          # rejestracje z SWAPSRV + lokalne
zlom wrapper heartbeat <moduł>          # jednorazowy heartbeat
zlom wrapper publish <temat> <tekst...> [--from NAZWA]
zlom wrapper subscribe <temat> [--raw] [--follow] [--interval SEK]
```

Opcje globalne przed komendą: `--server URL`, `--state-dir KATALOG`,
`--manifest-dir KATALOG`. Adres SWAPSRV: `SWAPSRV_URL`, domyślnie
`http://127.0.0.1:7421`; token wyłącznie `SWAPSRV_TOKEN` (nigdy argv —
widać go w `ps`). Zapis do SWAPSRV wymaga serwera z uploadem
(`swapsrv serve --allow-upload --token ...`).

## Manifest

`Programs/wrappers/zlom-db.rdza` (kolejność szukania:
`--manifest-dir`, `$ZLOM_WRAPPER_DIR`, `~/.zlom/wrappers`,
`./Programs/wrappers`, katalogi względem binarki `zlom`; znane
programy mają też wpis wbudowany, więc sam zainstalowany `zlom`
uruchomi je z PATH bez repo):

```text
wrapper {
    name = "zlom-db"                  # a-z, 0-9, -, _
    version = "0.1.0"
    description = "Lokalna baza ZLOM"
    command = ["zlom-db"]             # argv, bez shella
    capabilities = ["database", "kv"] # deklaracja do discovery
    publish = ["zlom-db.events"]      # tematy IPC (deklaracja)
    subscribe = ["zlom-db.queries"]
    autonomous = true                 # false = wrapper nie uruchamia
    restart = "on-failure"            # never | on-failure (nadzorca)
    restart_max = 3
    heartbeat_secs = 10               # 1..=3600
}
env { ZLOM_DB_PATH = "/tmp/db.rdza" }  # opcjonalne; nie SWAPSRV_TOKEN
                                       # ani ZLOM_WRAPPER* (ustawia wrapper)
```

Binarka modułu szukana jest w: ścieżce jawnej z `command`, PATH,
`~/.zlom/bin`, `Programs/<nazwa>/target/{release,debug}/<nazwa>`
względem katalogu roboczego i binarki `zlom` (układ repo przed
instalacją). Brak binarki to jawny błąd przy `run` i wpis
`brak binarki` w `list` — tak zachowuje się np. `zlom-usb`, dopóki
program nie zostanie zbudowany.

## Protokół SWAPSRV

SWAPSRV zna tylko artefakty, więc rejestracja i IPC są artefaktami
`.rdza` (kind `rdza-package`) nadpisywanymi z `X-Force`, wersja
protokołu `0.1.0`:

| Cel | Moduł SWAPSRV | Plik | Blok |
| --- | --- | --- | --- |
| rejestracja/heartbeat | `wrapper-<nazwa>` | `registration.rdza` | `wrapper_registration` (name, version, pid, status, started, heartbeat, capabilities, publish, subscribe, host) |
| wiadomość IPC | `wrapper-ipc-<temat>` (kropki → `_`) | `message.rdza` | `wrapper_message` (topic, from, ts, payload) |
| discovery | `GET /` + `GET /module/wrapper-<nazwa>/0.1.0` | — | lista modułów `wrapper-*` bez IPC |

Równoważnie ręcznie, np. heartbeat własnego programu:

```sh
swapsrv put wrapper-moj-program 0.1.0 registration.rdza --force
swapsrv get wrapper-ipc-zlom-db_events 0.1.0
```

IPC trzyma **ostatnią wiadomość na temat** (to kanał sterujący/
statusowy, nie kolejka): payload tekstowy do 64 KiB, znaki kontrolne
poza `\n\t\r` odrzucane. Pliki i większe dane idą zwykłym
`swapsrv put`. `subscribe --follow` odpytuje co `--interval` sekund
(domyślnie 2) i wypisuje tylko zmiany, do Ctrl-C.

## Fallback lokalny

Start modułu nigdy nie zależy od SWAPSRV. Gdy serwer nie odpowiada
albo odmawia zapisu (np. upload wyłączony, 403), rejestracja i IPC
lądują w katalogu stanu (`~/.zlom/wrappers-state/registry|ipc`,
zmiana: `$ZLOM_WRAPPER_STATE` albo `--state-dir`), a komenda mówi
wprost, że działa lokalnie i dlaczego. `discover` scala rejestracje
z SWAPSRV z lokalnymi (wpis z SWAPSRV wygrywa per nazwa) i przy
niedostępnym serwerze pokazuje lokalne z powodem.

Stan lokalny jest zawsze: `<nazwa>.state.rdza` (pid, status,
heartbeat, kod wyjścia, źródło rejestracji) i `<nazwa>.log`
(stdout/stderr modułu w tle). Status liczony jest ze stanu i żywego
pid: `running` w pliku przy martwym pid pokazuje się jako `stale`,
nie udaje działającego modułu.

## Środowisko modułu

Uruchomiony program dostaje: `ZLOM_WRAPPER=1`,
`ZLOM_WRAPPER_MODULE=<nazwa>`, `ZLOM_WRAPPER_STATE=<katalog stanu>`,
`SWAPSRV_URL=<adres>` oraz dziedziczony `SWAPSRV_TOKEN` (jeśli był
w środowisku wrappera) i zmienne z bloku `env` manifestu.

## Nadzorca (`--foreground`)

Wrapper zostaje na pierwszym planie: heartbeat co `heartbeat_secs`,
restart przy `restart = "on-failure"` do `restart_max` razy
(przerwa 1 s), SIGINT/SIGTERM nadzorcy kończy moduł SIGTERM-em
i nadzorca zwraca `128+sygnał`; inaczej zwraca kod wyjścia modułu.
W trybie w tle heartbeat odświeża tylko nadzorca albo jawne
`zlom wrapper heartbeat <moduł>` — moduł autonomiczny może też sam
publikować własną rejestrację protokołem powyżej.

## Ograniczenia (uczciwie)

- IPC to ostatnia wiadomość na temat, bez kolejki, potwierdzeń
  i subskrypcji push; `--follow` to polling.
- Rejestracja jest deklaracją (pid/host z maszyny publikującej);
  discovery nie weryfikuje, czy proces naprawdę żyje — od tego jest
  wiek heartbeatu i lokalny `status`.
- Klient mówi tylko HTTP (localhost/Tor onion), jak klient `swapsrv`;
  https odrzuca jawnie.
- Tematy `publish`/`subscribe` w manifeście to deklaracja do
  discovery, wrapper ich nie wymusza.
