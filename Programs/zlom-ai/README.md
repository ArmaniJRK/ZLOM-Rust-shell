# ZLOM-AI — offline'owy lokalny asystent

[English](README.en.md)

Lokalny asystent środowiska ZLOM: odpowiada z wbudowanej bazy wiedzy
i reguł (PL/EN), wyjaśnia komendy powłoki, podpowiada następne kroki
i diagnozuje własną konfigurację. Rdzeń Rust plus rdzeń MOULD obok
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
    zlom-ai --json ask "czym jest MOULD?"   # wyjście JSON
    zlom-ai -h                           # pełna pomoc; man/zlom-ai.1

Aliasy PL: `zapytaj`, `czat`, `diagnoza`, `wyjasnij`, `podpowiedz`,
`historia`, `wiedza`, `prywatnosc`. Opcje globalne stoją przed
komendą; wszystko po komendzie jest jej argumentem.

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

## Testy

    cargo test
