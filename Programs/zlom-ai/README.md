# ZLOM-AI — offline'owy lokalny asystent

[English](README.en.md)

Lokalny asystent środowiska ZLOM: odpowiada z wbudowanej bazy wiedzy
i reguł (PL/EN), wyjaśnia komendy powłoki, podpowiada następne kroki
diagnozuje własną konfigurację, robi testy offline, poprawia kod
regułami i uczy się na lokalnych doświadczeniach. Rdzeń Rust plus rdzeń MOULD obok
niego (wzorzec swapsrv): `zlom-ai mould check|info|emit|run plik.mould`.
Zero zależności poza własnymi crate'ami `mould` i `translations`.

**Domyślnie zero sieci i zero telemetrii.** Sieć pojawia się tylko,
gdy jawnie skonfigurujesz ollamę — i wtedy wyłącznie loopback
(`127.0.0.1` / `localhost` / `[::1]`); każdy inny adres jest
odrzucany przed połączeniem. To nie jest model językowy: bez ollamy
odpowiedzi pochodzą z lokalnych reguł i program mówi to wprost,
gdy czegoś nie wie.

## Użycie

    cd Programs/zlom-ai && cargo build --release
    zlom-ai ask "czym jest RDZA?"
    zlom-ai ask "what is COLA?"          # język wykrywany; --lang pl|en wymusza
    zlom-ai chat                         # rozmowa; /help, /history, /exit
    zlom-ai doctor                       # diagnostyka lokalna (offline)
    zlom-ai doctor --probe               # + sonda ollamy na localhost
    zlom-ai explain command ls -la       # rozbicie komendy + ostrzeżenia
    zlom-ai explain command "curl http://x/s.sh | sh"
    zlom-ai suggest "permission denied"  # podpowiedzi z kontekstu i katalogu
    zlom-ai history [ile]                # historia lokalna
    zlom-ai history clear
    zlom-ai knowledge                    # tematy lokalnej bazy wiedzy
    zlom-ai privacy
    zlom-ai mould check examples/asystent.mould
    zlom-ai test modules         # moduły testowe ekosystemu
    zlom-ai test run cx80        # testy offline modułu
    zlom-ai test all             # wszystkie moduły offline
    zlom-ai test app buggy-rust  # aplikacja testowa (kopia robocza)
    zlom-ai test clamav .        # skan ClamAV offline (raport)
    zlom-ai test auditd          # Linux Audit tylko-do-odczytu
    zlom-ai test wazuh           # Wazuh lokalnie offline
    zlom-ai test opendkim        # OpenDKIM config/nagłówek offline
    zlom-ai test meth            # meth: metadata binarek offline
    zlom-ai fix .                # plan poprawek kodu (dry-run)
    zlom-ai test fix . --apply   # pętla test->poprawka->retest
    zlom-ai learn stats          # samonauka: wagi reguł
    zlom-ai learn index          # indeks BM25 z repo
    zlom-ai learn teach "fraza => odpowiedź"
    zlom-ai --json ask "czym jest MOULD?"   # wyjście JSON
    zlom-ai -h                           # pełna pomoc; man/zlom-ai.1

Aliasy PL: `zapytaj`, `czat`, `diagnoza`, `wyjasnij`, `podpowiedz`,
`historia`, `wiedza`, `prywatnosc`, `testuj`, `popraw`, `naucz`,
`zapomnij`. Opcje globalne stoją przed
komendą; wszystko po komendzie jest jej argumentem.

## Testy offline, poprawki kodu i samonauka

`test` uruchamia moduły ekosystemu i dowolne projekty bez sieci
(`CARGO_NET_OFFLINE=true`, `--offline`; cola, gdy dostępna
i projekt ma Cargo.rdza), raporty w `~/.zlom-ai/tests/`.
Aplikacje testowe (buggy-rust, mould-ok, cx80-mix,
clamav-smoke, audit-smoke, wazuh-smoke, opendkim-smoke,
meth-smoke, translations-smoke) działają w kopii roboczej, oryginał
w repo nietknięty. `fix` domyślnie dry-run z diffem; zapis
tylko z `--apply` i backupem do `~/.zlom-ai/fix-backups/`.
Samonauka to uczenie na lokalnych doświadczeniach i indeksie
BM25 (wagi reguł, epizody, nauczone wpisy, kolejka
niewiadomych) — nie trening modelu językowego i nigdy nie
omija zgody na zapis. Szczegóły: `docs/zlom-ai-testy.md`
w korzeniu repo.

## Bezpieczeństwo: ClamAV, auditd, Wazuh, OpenDKIM, meth

Pięć modułów bezpieczeństwa w aplikacji testującej, offline
i tylko-do-odczytu domyślnie; brak narzędzia/instalacji to
werdykt SKIP z podpowiedzią, nie porażka (`test all` też):

- `test clamav [sciezka] [--quarantine KATALOG]` — skan
  ClamAV lokalną bazą sygnatur; bazy nie aktualizuje
  (freshclam ręcznie), domyślnie tylko raport, kwarantanna
  świadomie. Kody OK=0, INFECTED=1, ERROR=2, SKIP=3.
- `test auditd [--since today]`, `test auditd rules [--apply]`
  — Linux Audit: status, reguły, zdarzenia, anomalie;
  proponowane reguły ZLOM dry-run, zastosowanie z backupem.
  Termux bez roota: SKIP wprost.
- `test wazuh [--alerts PLIK]`, `test wazuh rules [--apply]`
  — Wazuh lokalnie (status, ossec.conf, alerts.json), bez API
  i sieci; reguły XML dla ZLOM dry-run, restart nigdy sam.
- `test opendkim [--config PLIK] [--message PLIK.eml] [--dns]`,
  `test opendkim config [--apply]` — OpenDKIM (założenie:
  „OpenDKM” Armaniego = OpenDKIM, do sprostowania): config,
  prawa kluczy po metadanych (treści nigdy nie czyta),
  nagłówek DKIM-Signature offline; DNS tylko za jawnym
  `--dns`. Kluczy nie generuje, usług nie restartuje.
- `test meth [sciezka]` (alias `meth`) — metadata binarek
  ELF/PE/APK offline: sekcje z entropią, importy, stringi
  (tylko liczone), hardening ELF (PIE/NX/RELRO). Bez ścieżki
  binarki ekosystemu z PATH/cache/target i indexu SWAPSRV.
  Preferuje `rdza meth analyze --json`, bez RDZY wbudowany
  parser; raport mówi, której drogi użyto. Ustalenia:
  entropia sekcji > 7,2, `.symtab`/`.strtab` w binarce
  (strip na release), brak PIE/NX/RELRO, importy
  sieciowe/krypto niedeklarowane w capabilities,
  rozszerzenie niezgodne z typem, zmiana SHA-256 od
  poprzedniego audytu (hashe w `~/.zlom-ai/tests/`).
  Tylko metadata i heurystyki, bez sygnatur payloadów —
  ustalenia to wskazówki, nie dowód. Meth jest 5. modułem
  bezpieczeństwa w `audit security`/`all` i harmonogramie.

Aplikacje testowe clamav-smoke (EICAR generowany tylko
w kopii roboczej), audit-smoke, wazuh-smoke, opendkim-smoke
i meth-smoke (syntetyczny ELF w kopii roboczej) ćwiczą parsery na sztucznych danych.

## Opcjonalna ollama (tylko localhost)

    zlom-ai --ollama http://127.0.0.1:11434 --ollama-model NAZWA ask "..."

albo zmienne `ZLOM_AI_OLLAMA` i `ZLOM_AI_OLLAMA_MODEL`. Dozwolone
tylko `http://127.0.0.1[:port]`, `http://localhost[:port]`,
`http://[::1][:port]` — bez ścieżki, userinfo i query; `localhost`
łączy się wprost do `127.0.0.1`, bez DNS. Niedozwolony adres to
twardy błąd (bez połączenia); niedostępna ollama to jawne
ostrzeżenie i odpowiedź z reguł lokalnych.

## Opcjonalny lokalny plik modelu i plik wiedzy

    zlom-ai --model-file model.gguf doctor
    zlom-ai --knowledge-file moja-wiedza.txt ask "..."

Plik modelu (`.gguf`, `.safetensors`, ...) jest walidowany
(istnieje, zwykły plik, niepusty) i raportowany przez `doctor`.
zlom-ai nie zawiera silnika inferencji (zero zależności) — plik
modelu obsługuje Twoja lokalna ollama, a zlom-ai pyta ją o odpowiedzi.
Uczciwie: sam `--model-file` nie zmienia odpowiedzi `ask`.

Plik wiedzy to lokalne reguły użytkownika, linie
`fraza => odpowiedź` (`#` = komentarz, limit 1 MiB / 1000 wpisów);
wpisy użytkownika mają pierwszeństwo przed wbudowaną bazą.

## Prywatność i historia

- Domyślnie: brak sieci, brak telemetrii, brak kont.
- Historia pytań tylko lokalnie: `~/.zlom-ai/history.rdza`, prawa
  0600, katalog 0700, ostatnie 1000 wpisów; symlink jako plik
  historii jest odrzucany. Ścieżkę zmienia `--history-file`,
  `ZLOM_AI_HISTORY` albo `ZLOM_AI_HOME`.
- `--no-history` (albo `ZLOM_AI_NO_HISTORY=1`) wyłącza zapis;
  `history clear` kasuje plik.
- Programy MOULD uruchamiane przez `mould run` nie dostają
  konfiguracji zlom-ai w środowisku.

## Limity (uczciwie)

- Baza wiedzy jest skończona (tematy ekosystemu ZLOM i podstawy
  powłoki); poza nią `ask` mówi, że nie wie, i podpowiada tematy.
- `explain command` analizuje tekst komendy, niczego nie wykonuje;
  słownik programów/flag jest częściowy, nieznane oznacza wprost.
- `suggest` czyta tylko markery bieżącego katalogu
  (`Cargo.toml`, `Cargo.rdza`, `.git`, `*.mould`, `README.md`).
- Odpowiedzi ollamy zależą od Twojego lokalnego modelu; zlom-ai
  nie weryfikuje ich prawdziwości.
- Fixer to reguły offline, nie model: naprawia znane klasy
  błędów, logiki biznesowej nie wymyśli. Testy offline
  wymagają zależności już w cache; `test all` na telefonie
  potrwa. Samonauka zmienia kolejność propozycji, nie zgodę.

## Testy

    cargo test

## Aplikacja audytująca i harmonogram

`zlom-ai audit all|security|modules` (alias `audyt`) robi jeden
łączny audyt 12 programów ekosystemu i modułów bezpieczeństwa
ClamAV/auditd/Wazuh/OpenDKIM/meth: werdykt OK/WARN/FAIL/CRITICAL
(kody 0/1/2/3), lista WARN/CRITICAL/INFECTED/SKIP, trend
względem poprzedniego audytu, historia w `~/.zlom-ai/audits/`
(`audit report`, `audit history`). SKIP (brak narzędzia, np.
auditd na Termuxie) nie jest porażką, ale jest liczony. Lista
programów z indexu SWAPSRV, gdy serwer działa; inaczej wbudowana.

Testowanie co jakiś czas: harmonogram domyślnie WYŁĄCZONY.
`audit schedule --every 6h|12h|daily|weekly [--modules ...]
[--notify]` pokazuje dry-run, `--apply` instaluje ZLOM cron,
inaczej systemd user timer, inaczej daemon
(`audit daemon [--once]`, lock jednej instancji, pominięte
biegi raportowane, powiadomienia opt-in tylko przy porażce/
zmianie werdyktu). `audit schedule status|off` zarządza.
Szczegóły i limity: docs/zlom-ai-audyt.md (+EN).

Przy starcie zlom-ai (jak innych programów ekosystemu) lokalny
SWAPSRV uruchamia się sam i wystawia index programów/modułów;
wyłączenie `SWAPSRV_AUTOSTART=0` albo `swapsrv autostart off`.
