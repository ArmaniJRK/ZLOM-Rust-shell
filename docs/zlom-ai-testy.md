# ZLOM-AI: testy offline, poprawki kodu i samonauka

[English](zlom-ai-testy.en.md)

zlom-ai 0.2.0 dostał moduły testowe, aplikacje testowe, fixer
kodu i samonaukę offline. Wszystko działa bez sieci i bez
ollamy; zapis kodu tylko za zgodą (`--apply`, backup).

## Testy offline

    zlom-ai test modules            # moduły ekosystemu i komendy
    zlom-ai test run cx80           # jeden moduł
    zlom-ai test all [--fail-fast]  # wszystkie moduły
    zlom-ai test [sciezka]          # dowolny projekt
    zlom-ai test report             # ostatni raport

Wybór komendy: `cola test --offline`, gdy cola jest dostępna
i projekt ma `Cargo.rdza`/`Cola.rdza`; inaczej
`cargo test --offline`. Środowisko dziecka ma
`CARGO_NET_OFFLINE=true`, proxy usunięte, limit czasu
(`ZLOM_AI_TEST_TIMEOUT_SECS`, domyślnie 1800 s) i wyjścia.
Offline znaczy bez sieci: zależności muszą już być w cache.
Wynik per moduł: passed/failed/ignored, czas, nazwy padniętych
testów, pierwsze linie błędów, werdykt i kod wyjścia; `--json`
daje wyjście maszynowe. Raporty lądują w `~/.zlom-ai/tests/`
(0600/0700). Korzeń repo wykrywany w górę od katalogu albo
`--root KATALOG_REPO`.

Moduły: zlom, rdza-cola, mould, translations, swapsrv, cx80,
zlom-edit, zlom-proc, zlom-db, zlom-dev, zlom-ai, zlom-usb
oraz bezpieczeństwa: clamav, auditd, wazuh, opendkim
(0.2.1; SKIP bez narzędzi/instalacji nie jest porażką
`test all`, INFECTED/WARN/CRITICAL/ERROR są).

## Aplikacje testowe

    zlom-ai test apps
    zlom-ai test app buggy-rust [--apply]

buggy-rust (celowe błędy Rust), mould-ok (MOULD check/run),
cx80-mix (CX80 check/run, gdy cx80 dostępny, inaczej SKIP),
clamav-smoke (czysty plik + EICAR generowany tylko w kopii
roboczej), audit-smoke i wazuh-smoke (sztuczne logi/alerty),
opendkim-smoke (syntetyczny config i nagłówek DKIM),
translations-smoke (py/rust/mould tam i z powrotem).
Zawsze kopia robocza w `~/.zlom-ai/test-apps-work/`; oryginał
w repo (`Programs/zlom-ai/test-apps/`) nietknięty, wyłączony
z pakietu cargo przez `package.exclude`.

## Poprawianie kodu

    zlom-ai fix [sciezka]                       # dry-run: plan + diff
    zlom-ai fix [sciezka] --apply               # zapis + backup + retest
    zlom-ai fix [sciezka] --only fmt,clippy,compiler
    zlom-ai test fix [sciezka|app NAZWA] [--apply] [--rounds N]

Domyślnie dry-run, nic nie pisze. `--apply` najpierw backup
kandydatów do `~/.zlom-ai/fix-backups/<timestamp>/` (komenda
przywrócenia w raporcie), potem poprawki, retest i raport, czy
pomogło; jak dalej czerwono, mówi wprost. Reguły offline:
diagnostyki rustc (brak mut/średnika, println bez `!`,
`=` zamiast `==`, literówka z podpowiedzią rustc, nieużywane
importy/zmienne), skany wzorców, MOULD `()` -> `[]`, duplikat
funkcji CX80 tylko raport, `cargo fmt`, opcjonalnie
`cargo clippy --fix --offline` tylko z `--only clippy`
i `--apply`. Limity: maks. 200 plików po 512 KiB, tylko
.rs/.mould/.cx80, bez target/.git, symlinki i ucieczka poza
projekt odrzucane. To reguły, nie model: logiki biznesowej
fixer nie wymyśli.

## Samonauka offline

Uczenie na lokalnych doświadczeniach i indeksie wiedzy —
**nie trening modelu językowego**.

    zlom-ai learn stats
    zlom-ai learn index [katalog]     # indeks BM25 z repo
    zlom-ai learn teach "fraza => odpowiedź"
    zlom-ai learn forget <fraza|--all>
    zlom-ai learn unknown
    zlom-ai learn good|bad
    zlom-ai learn export|import plik.rdza

Pamięć w `~/.zlom-ai/learning/` (0700/0600, limity i rotacja):
epizody test/fix z uogólnioną sygnaturą błędu (bez ścieżek,
linii i nazw zmiennych), feedback, pytania bez odpowiedzi,
nauczone wpisy, indeks. Sekrety redagowane przed zapisem.
Każda reguła fixera ma wagę: sukces +, porażka -, wygładzanie
Laplace'a, powolny zanik (połowa po 30 dniach). Plan poprawek
sortowany nauczoną skutecznością dla sygnatury i języka;
eksploracja epsilon dotyczy tylko kolejności propozycji
w dry-run, nigdy auto-zapisu — `--apply` i zgoda dalej
obowiązują. Raport fix pokazuje „nauczona skuteczność reguły
X: 7/9”, gdy są dane.

Indeks BM25 (własna implementacja, zero zależności) skanuje
README/man/docs/CHANGELOG i komentarze w kodzie, przyrostowo
po hashach plików. `ask`: najpierw zasady bezpieczeństwa
i reguły wbudowane/nauczone, potem indeks z podaniem źródła
(plik), a jak nie wie — zapisuje pytanie do kolejki
niewiadomych i mówi wprost. Nauczone wpisy mają pierwszeństwo
przed indeksem, ale nie przed zasadami bezpieczeństwa.

## Bezpieczeństwo: ClamAV, auditd, Wazuh, OpenDKIM (0.2.1)

    zlom-ai test clamav [sciezka] [--quarantine KATALOG]
    zlom-ai test auditd [--since today] | test auditd rules [--apply]
    zlom-ai test wazuh [--alerts PLIK] | test wazuh rules [--apply]
    zlom-ai test opendkim [--config PLIK] [--message PLIK.eml] [--dns]
    zlom-ai test opendkim config [--apply]

Wszystkie offline i tylko-do-odczytu domyślnie; raporty
w `~/.zlom-ai/tests/` (0600), `--json`, epizody samonauki bez
treści plików/logów/alertów. Brak narzędzia/instalacji albo
uprawnień to SKIP z podpowiedzią (kody: ClamAV/auditd/OpenDKIM
OK=0, INFECTED/WARN=1, ERROR=2, SKIP=3; Wazuh OK=0, WARN=1,
CRITICAL=2, ERROR=3, SKIP=4).

- ClamAV skanuje lokalną bazą sygnatur i nigdy nie woła
  freshclam (aktualizacja ręcznie, online); domyślnie tylko
  raport, kwarantanna dopiero `--quarantine` (0700, log,
  bez nadpisywania). Jakość wykrywania = baza i jej świeżość.
- auditd: status/reguły/zdarzenia, anomalie (nieudane
  logowania, exec z /tmp, zmiany /etc/passwd|shadow|sudoers,
  enabled 0). Reguły ZLOM dry-run; `--apply` z backupem.
  Termux bez roota: SKIP wprost; heurystyka, nie SIEM.
- Wazuh: tylko lokalne pliki/komendy agenta lub managera,
  bez API/dashboardu/sieci; alerts.json po poziomach/grupach,
  FIM/SCA/auth. Reguły XML dry-run; `--apply` z backupem,
  restart nigdy automatycznie. client.keys nieczytane.
- OpenDKIM (założenie: „OpenDKM” = OpenDKIM, do
  sprostowania): config, prawa kluczy po metadanych (treści
  nigdy nie czyta), format DKIM-Signature offline; rekord DNS
  selektora tylko za jawnym `--dns`. Kluczy nie generuje,
  usług nie restartuje. Pełna weryfikacja DKIM wymaga DNS
  i kanonizacji MTA; moduł nie zastępuje testu wysyłki.
