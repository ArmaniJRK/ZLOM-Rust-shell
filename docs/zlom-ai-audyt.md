# Aplikacja audytująca zlom-ai i autostart SWAPSRV

Mała paczka bezpieczeństwa ekosystemu ZLOM: moduły ClamAV, auditd,
Wazuh, OpenDKIM i meth zebrane w aplikacji audytującej zlom-ai, która
testuje wszystkie programy co jakiś czas, a serwer SWAPSRV
uruchamia się sam przy starcie któregokolwiek programu i wystawia
index programów/modułów do współdzielenia.

Założenie: „OpenDKM” Armaniego rozumiemy jako OpenDKIM
(podpisywanie i weryfikacja poczty DKIM, milter), bo narzędzie
bezpieczeństwa o nazwie OpenDKM nie występuje. Jak chodziło
o coś innego — sprostuj, moduł da się podmienić.

## Audyt łączny

```bash
zlom-ai audit all          # 12 programów + ClamAV/auditd/Wazuh/OpenDKIM/meth (17 modułów)
zlom-ai audit security     # tylko 5 modułów bezpieczeństwa
zlom-ai audit modules      # tylko 12 programów
zlom-ai audyt              # alias
zlom-ai audit all --json
zlom-ai audit report       # ostatni audyt
zlom-ai audit history      # historia audytów
```

Jeden łączny raport: werdykt (OK/WARN/FAIL/CRITICAL, kody
wyjścia 0/1/2/3), lista WARN/CRITICAL/INFECTED/SKIP, trend
względem poprzedniego audytu tego zakresu (lepiej/gorzej/bez
zmian/pierwszy) i status SWAPSRV (autostart, liczba programów
w indexie, bind tylko localhost — WARN, jak szerzej).
SKIP (brak narzędzia, np. auditd/Wazuh/OpenDKIM na Termuxie)
nie jest porażką audytu, ale jest jawnie liczony.
Historia: `~/.zlom-ai/audits/` (0600, rotacja 100 audytów).
Lista programów do audytu pochodzi z indexu SWAPSRV, gdy serwer
działa; bez serwera obowiązuje lista wbudowana.

Moduły bezpieczeństwa osobno: `zlom-ai test clamav|auditd|wazuh|opendkim|meth`
(szczegóły: docs/zlom-ai-testy.md). Domyślnie tylko odczyt/raport,
offline; kwarantanna, reguły i config tylko świadomie z `--apply`
i backupem. ClamAV nie aktualizuje bazy (freshclam ręcznie),
OpenDKIM sprawdza DNS tylko za jawnym `--dns`.
Meth (`test meth [sciezka]`, alias `meth`) analizuje metadata
binarek ELF/PE/APK offline: sekcje z entropią, importy,
hardening PIE/NX/RELRO; bez ścieżki binarki ekosystemu.
Preferuje `rdza meth analyze --json`, inaczej wbudowany
parser. Ustalenia to heurystyki (entropia > 7,2, .symtab,
brak PIE/NX/RELRO, niedeklarowane importy sieciowe, zmiana
SHA-256), bez sygnatur payloadów — wskazówki, nie dowód.

## Testowanie co jakiś czas (harmonogram)

Harmonogram jest domyślnie **wyłączony**. Włączasz go świadomie:

```bash
zlom-ai audit schedule --every daily            # dry-run: co by zainstalował
zlom-ai audit schedule --every 6h --modules security --notify --apply
zlom-ai audit schedule status
zlom-ai audit schedule off
zlom-ai audit daemon --once                     # jeden bieg ręcznie
zlom-ai audit daemon                            # pętla w tle
```

Interwały: `6h|12h|daily|weekly`, zakres `--modules all|security|lista`.
Backend przy `--apply`: najpierw ZLOM cron
(`zlom cron add --name zlom-ai-audit --every 6h -- zlom-ai audit all`;
wymaga działającego daemona cron ZLOM: `zlom cron daemon --detach`),
inaczej systemd user timer (tylko Linux z systemd), inaczej daemon
i jasna instrukcja. Stan: `~/.zlom-ai/schedule.rdza` (0600):
ostatni/następny bieg, ostatni werdykt, pominięte biegi wykrywane
i raportowane. Daemon ma lock jednej instancji i log z rotacją.
Powiadomienia tylko opt-in `--notify` (dzwonek +
notify-send/termux-notification, gdy dostępne) i tylko przy
porażce albo zmianie werdyktu — bez spamu przy OK.

Na telefonie (Termux): najprościej daemon w osobnej sesji Termuxa
albo ZLOM cron z daemonem cron. Android może ubić proces w tle —
pominięte biegi pokaże następny audyt/status. auditd/Wazuh/OpenDKIM
na Termuxie zwykle SKIP; ClamAV działa po `pkg install clamav`
i jednorazowym `freshclam` online.

## Autostart SWAPSRV i index

Przy starcie programów ekosystemu (zlom, cx80, rdza, cola,
mouldc, translate, zlom-ai, zlom-edit, zlom-proc, zlom-db,
zlom-dev, zlom-usb) wspólny moduł `swapsrv_autostart` sprawdza
zdrowie lokalnego SWAPSRV (GET /health na 127.0.0.1:7421, krótki
timeout, startu nie blokuje). Jak serwer nie działa, uruchamia
daemon w tle pod lockiem przeciw wyścigowi kilku programów
naraz (pid/log w `~/.swapsrv/`, 0700/0600, bind tylko localhost
domyślnie, token zapisu jak dotychczas). Porażka autostartu to
ostrzeżenie, program działa dalej. Pomijany przy `-h`/`--version`
i w testach (`SWAPSRV_AUTOSTART=0`). SWAPSRV sam siebie nie
autostartuje.

```bash
swapsrv autostart status|on|off
swapsrv ensure     # idempotentnie zapewnij serwer
swapsrv stop       # tylko własny daemon z pidfile (weryfikacja procesu)
swapsrv index [--json] [--capability X] [--search TEKST] [--format rdza]
cx80 index [--json]
zlom wrapper discover   # discovery przez index + rejestracje
```

Wyłączenie: `SWAPSRV_AUTOSTART=0` albo `autostart = false`
w `~/.swapsrv/config.rdza`. Autostart działa, gdy binarka swapsrv
jest w PATH, obok programu, w `$PREFIX/bin` albo cache RDZA;
inaczej ciche ostrzeżenie tylko przy wymuszeniu env=1.

Index (`GET /index`, JSON albo `?format=rdza`, filtry
`?capability=` i `?search=`) wystawia do współdzielenia:
programy ekosystemu z wersjami, wrappery z
`Programs/wrappers/*.rdza` (nazwa, wersja, opis, capabilities,
publish/subscribe, autonomous) i opublikowane moduły (nazwa,
wersja, kind, platforma, SHA-256, rozmiar). Cache odświeża się
po zmianie manifestów/modułów. Odczyt lokalny bez tokenu tylko
z loopback; zapis/publikacja dalej token + zgoda. Index nie
zawiera sekretów, tokenów ani ścieżek domowych i jest lokalny —
to nie publiczny rejestr. Daemon żyje do `swapsrv stop` albo
restartu urządzenia; na Termuxie Android może ubić proces w tle,
wtedy następny program ekosystemu podniesie go znowu.

## Limity uczciwie

- ClamAV: jakość wykrywania = baza sygnatur i jej świeżość;
  offline skan bazy nie aktualizuje; kwarantanna to przeniesienie,
  nie leczenie pliku.
- auditd: na Termuxie bez roota praktycznie niedostępny; logi
  zwykle wymagają roota; anomalie to heurystyka, nie SIEM.
- Wazuh: tylko lokalne pliki/komendy, bez API/dashboardu/sieci;
  raport nie zastępuje konsoli Wazuh.
- OpenDKIM: config i format; pełna weryfikacja wymaga klucza
  publicznego z DNS i kanonizacji MTA; nie zastępuje testu
  wysyłki poczty.
- Harmonogram: daemon działa tylko, gdy proces żyje; ZLOM cron
  wymaga daemona cron ZLOM; systemd timer tylko Linux.
- Autostart: wymaga binarki swapsrv w PATH/obok programu;
  index lokalny, nie publiczny rejestr.
