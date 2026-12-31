# RDZA — menedżer pakietów, aplikacji i narzędzi

[English](README.en.md) [Historia zmian](CHANGELOG) [Changelog
EN](CHANGELOG.en.md) [Integracje i narzędzia](docs/integrations-and-tools.md)
[Integrations EN](docs/integrations-and-tools.en.md) EN](CHANGELOG.en.md) ·
[Integracje i narzędzia](docs/integrations-and-tools.md) · [Integrations
EN](docs/integrations-and-tools.en.md)

RDZA to ekosystem do zarządzania pakietami, aplikacjami, zależnościami i
procesami budowania. Aktualny program użytkowy jest napisany w Rust i
udostępnia CLI pod nazwą **RDZA** (polecenie: `rdza`). Projekt jest rozwijany;
poniżej rozdzielono funkcje zaimplementowane, eksperymentalne i docelowe.

## Nazwy i odpowiedzialności

- **RDZA** — menedżer pakietów i program CLI: metadane, indeksy,
wersje, zależności, instalacja, cache i synchronizacja.
Binarium nazywa się `rdza`.
- **COLA** — konfigurowalny backend budowania, testowania
i pakowania projektów. Nie jest menedżerem pakietów ani translatorem.
- **ZŁOM** — niezależny projekt powłoki systemowej w Rust.
Obecnie prototyp w katalogu `zlom/`, niezależny od RDZA/COLA.

Repozytorium nazywa się RDZA-manager, ale Cargo definiuje pakiet i binarium
jako rdza, wersję 0.5.0, Rust Edition 2021 i minimalny Rust 1.85. Nazwa
repozytorium, ekosystemu i programu opisują różne poziomy projektu.

## Szybki start

Wymagany jest Rust/Cargo zgodny z ustawieniem rust-version w Cargo.toml.

    cargo test
    cargo build --release
    ./target/release/rdza --help

## RDZA — funkcje menedżera pakietów

Program obsługuje pakiety lokalne, źródła Git, zdalny indeks, wersjonowanie
semver i zależności. Manifest rdza.rdza (własny format RDZA) opisuje nazwę, wersję, rodzaj pakietu,
język, target, aplikację, zależności i wymagania środowiska.

    rdza install <PAKIET[@WERSJA]|ŚCIEŻKA|GIT_URL>
    rdza remove <PAKIET>          # alias: uninstall
    rdza update [PAKIET]           # alias: upgrade
    rdza search <TEKST>
    rdza info <PAKIET>             # alias: show
    rdza list                      # alias: ls
    rdza refresh
    rdza plan <PAKIET[@WERSJA]>
    rdza repo list|add|remove|enable|disable  # zestaw: main/swapsrv/testing/mirror, docs/repositories.md
    rdza repo keygen|sign|verify  # podpis indeksu Ed25519, klucz w ~/.rdza/keys
    rdza key list|add|remove
    rdza profile list|show|install <PLIK>
    rdza doctor
    rdza lock
    rdza sync
    rdza history
    rdza download <PAKIET[@WERSJA]>
    rdza outdated
    rdza check
    rdza freeze
    rdza cache list
    rdza cache clean
    rdza run <APLIKACJA> [ARGUMENTY...]
    rdza registry

Znaczenie wybranych poleceń:
- download pobiera archiwum do cache i sprawdza SHA-256; nie instaluje go.
- plan sprawdza wymagania i prezentuje plan zależności przed instalacją.
- lock zapisuje rozwiązane wersje do rdza.lock; sync odtwarza wersje z
lockfile.
- check sprawdza zgodność zainstalowanych zależności; freeze wypisuje migawkę
pakietów.
- remove chroni pakiety wymagane przez inne zainstalowane pakiety.
- instalacja profilu jest wstępnie sprawdzana i wykonywana jako transakcja; w
razie błędu nowe instalacje są wycofywane.
- doctor diagnozuje środowisko i spójność instalacji.

### Rejestry, integralność i instalacja

- Wiele nazwanych rejestrów HTTPS.
- Indeks z wersjami semver, URL archiwum i SHA-256.
- Weryfikacja SHA-256 archiwum przed ekstrakcją oraz walidacja ścieżek
archiwum.
- Podpisy indeksu Ed25519: `rdza repo keygen|sign|verify` (klucz prywatny
  w `~/.rdza/keys`, nigdy w repo), weryfikacja przy update dla repo `--signed`
  i zarządzanie zaufanymi kluczami (docs/repositories.md).
- Wymuszanie podpisów przez require_signatures = true w bloku rdza w ~/.rdza/config.rdza.
- Wykrywanie cykli zależności, kontrola reverse dependencies i transakcyjny
rollback.
- Wymagania hosta mogą deklarować tools, runtimes i libraries. Programy są
sprawdzane w PATH, biblioteki przez pkg-config; RDZA nie instaluje
automatycznie systemowych bibliotek hosta.

Podpis indeksu i suma archiwum to różne mechanizmy. Aktualna implementacja
weryfikuje podpis indeksu, nie podpis wydawcy każdego archiwum. Bez wymuszenia
podpisów indeks bez podpisu może być akceptowany z ostrzeżeniem.

### Sandbox skryptów i buildów

Skrypty maintainerów i buildy (backendy RDZA, kroki COLA, delegacja
cargo/make w cola, narzędzia APK, auto-translate, moduły audytu)
działają w sandboxie wybieranym przez użytkownika:
`--sandbox=full|limits|off` (flaga > `RDZA_SANDBOX` > config
`sandbox { mode = "limits" }` > domyślnie `limits`).

- `full`: Linux + bubblewrap — namespace'y, root read-only, zapis
  tylko katalog projektu/pakietu i `/tmp`, brak sieci, seccomp,
  czyste środowisko. Gdy niedostępny (brak bwrap, Termux/Android,
  macOS/Windows), polecenie nie jest uruchamiane i wraca jasny błąd —
  nigdy cichy downgrade do słabszego trybu.
- `limits` (domyślny): allowlista środowiska (sekrety odrzucane),
  timeout z zabijaniem grupy procesów, rlimity CPU/pliku. Bez
  izolacji filesystemu i sieci.
- `off`: jawnie bez sandboxa, pełne środowisko.

Zgoda na skrypty maintainerów jest osobna od potwierdzenia
instalacji (prompt albo `RDZA_ALLOW_SCRIPTS=1`); `RDZA_YES=1` jej nie
zastępuje. Pełny audyt bezpieczeństwa: docs/audit.md.

### Windows

`cargo check --target x86_64-pc-windows-gnu --all-targets` przechodzi
bez ostrzeżeń. Degradacja jest jawna, nigdy cicha: sandbox `full` jest
niedostępny (jasny błąd, polecenie nie startuje), `limits` daje
allowlistę środowiska i timeout z zabiciem procesu (bez rlimitów i
grup procesów — to mechanizmy unixowe), tryby plików 0600/0755 nie są
stosowane (ACL Windows), katalog domowy brany jest z `USERPROFILE`,
a narzędzia Android (`cola apk`/`flash`) szukane są też jako
`adb.exe`/`fastboot.exe` w `PATH`, `%USERPROFILE%\.rdza\bin`
i `COLA_TOOLS_DIR`.

### TUI i profile

Polecenie rdza tui (alias rdza ui) uruchamia interaktywny menedżer w stylu
aptitude: przeglądanie rejestru i pakietów lokalnych, filtrowanie,
odświeżanie, instalacja i usuwanie po potwierdzeniu.

Skróty: ↑/↓ lub j/k — wybór; / — wyszukiwanie; Tab — wszystkie/zainstalowane;
i — instalacja; d — usuwanie; R — odświeżenie; q — wyjście.

Profile .rdza definiują zestawy pakietów instalowane wspólnie. Przykład
znajduje się w dokumentacji i konfiguracjach projektu.

## Backendy budowania i COLA

Wspólne polecenie rdza build wykrywa backend lub pozwala wskazać go przez
--system. Obsługiwane ścieżki integracji obejmują Cargo, CMake, Make, npm,
Python, Gradle/Kotlin i COLA. Dostępność zależy od narzędzi i konfiguracji
hosta.

COLA jest konfigurowalnym backendem cyklu życia projektu opisanym w pliku
Cola.rdza. Akcje:

    cola deps
    cola configure
    cola build
    cola test
    cola check
    cola install
    cola package
    cola clean
    cola rebuild

COLA stoi też w miejscu cargo i make. Komendy cargo (build --release,
check, test, run, add, remove, update, search, publish --yes, init,
new, fmt, clippy, doc, bench, tree, metadata, login/logout,
help <KOMENDA>) deleguje do prawdziwego cargo z tymi samymi
argumentami i kodem wyjścia. Komendy make: cola bez argumentów to cel
domyślny, cola <CEL>, -j N, -C KATALOG, -f PLIK, VAR=wartość.
APK w Rust: cola apk build|check|install|run albo cola build --apk.
Priorytet: flagi cargo do cargo; bez flag Cola.rdza przed Cargo.toml,
Cargo.toml przed Makefile. W miejscu cargo: alias cargo=cola albo
wrapper scripts/cargo (cola --install-alias). COLA deleguje do
cargo/make, nie reimplementuje ich wnętrzności. Szczegóły:
docs/cola.pl.md.

Recepta określa wymagane narzędzia/biblioteki oraz programy, argumenty,
katalog roboczy i środowisko kroków. Programy są uruchamiane bez pośrednictwa
powłoki; katalog roboczy musi pozostać w projekcie. COLA nie instaluje
pakietów systemowych. Plik Cola.rdza jest wykonywalną receptą — kroki działają w
sandboxie (domyślnie limits, patrz wyżej), ale recepta to nadal kod:
uruchamiaj wyłącznie zaufane definicje.

Własny backend: `rdza backend list|detect|run <build|test|install|clean>`,
szkielet nowego backendu generuje `rdza backend new <nazwa>` (deskryptor
COLA, stub modułu Rust, README, skrypty). Backend `script` buduje
projekt z `build.sh`/`test.sh`/`install.sh`/`clean.sh`. Szablon modułu:
`src/backend_template.rs`, przykład: `examples/backend-przyklad/`,
dokumentacja: `docs/backend.md`.

## Translacja i interoperacyjność

Rodzina języków obejmuje C, Node.js, Python, Rust, Kotlin i Ruby. Rejestr
opisuje 30 niezależnych tras kierunkowych, każdą o nazwie <źródło>2<cel>.

    rdza translate routes
    rdza translate plan python rust
    rdza translate python2rust wejscie.py [wyjscie.rs]

**30 wpisów nie oznacza 30 gotowych translatorów.** Aktualnie wykonywalny jest
eksperymentalny adapter Python → Rust o ograniczonym zakresie: typowana
funkcja, parametry i wynik int/bool, pojedynczy return, literały, nazwy,
nawiasy, minus jednoargumentowy, działania całkowitoliczbowe i ograniczona
postać if/else. Nieobsługiwana składnia jest odrzucana. Python int ma dowolną
precyzję, a mapowanie na Rust i64 jej nie zachowuje.

Pozostałe trasy są zarejestrowane, ale niezaimplementowane. Status produkcyjny
wymaga parsera, mapowania semantyki, generatora/bindingu, diagnostyki, testów
zgodności, obsługi zależności/licencji i CI. Szczegóły:
docs/language-interop.md, translations/README.md i docs/first-adapter.md.

**Zasada Rust-first:** Rust jest podstawowym językiem implementacji rdzenia i
domyślnym celem migracji. Pozostałe języki służą interoperacyjności, ponownemu
użyciu bibliotek i migracji kodu. Preferujemy FFI/ABI, oficjalne bindingi,
WebAssembly lub RPC przed przepisywaniem bibliotek.

## Android i APK

Docelowy kierunek zakłada logikę aplikacji w Rust, kompilację dla wybranych
Android ABI z Android NDK, integrację JNI/NativeActivity, dołączenie manifestu
i zasobów, a następnie pakowanie, wyrównanie, podpisanie i weryfikację APK
narzędziami Android SDK. Kotlin/Java może być cienkim mostem do API platformy.

To architektura docelowa, a nie deklaracja kompletnego automatycznego
pipeline'u APK. Pełne wsparcie wymaga backendu, testów ABI i
urządzeń/emulatorów, weryfikacji podpisu i CI.

## Szyfrowanie plików

Polecenia rdza crypto encrypt PLIK i rdza crypto decrypt PLIK.age używają
formatu age oraz szyfrowania hasłem (scrypt). Hasło jest wprowadzane bez echa,
wymagane jest minimum 12 bajtów, pliki wejściowe nie są nadpisywane, a nowe
pliki na Unixie otrzymują uprawnienia 0600. To nie jest własny algorytm
kryptograficzny ani mechanizm podpisywania pakietów.

    rdza crypto encrypt backup.tar
    rdza crypto decrypt backup.tar.age
    rdza crypto encrypt config.rdza --output config.rdza.age

## Audyt narzędzi i modułów

    rdza audit
    rdza audit --json
    rdza audit --strict
    rdza audit --run

Audyt sprawdza dostępność i wersje narzędzi, może emitować JSON i — po jawnym
podaniu --run — uruchamia skonfigurowane kontrole. Dodatkowe moduły opisuje
rdza-modules.rdza na podstawie rdza-modules.example.rdza. Konfiguracja
uruchamia programy z uprawnieniami użytkownika, więc używaj zaufanych wpisów.
Skanowanie Nikto wymaga jawnego, autoryzowanego celu przez RDZA_NIKTO_TARGET.

## Transport Tor/HTTPS

RDZA pobiera indeksy i archiwa po HTTPS (rustls), opcjonalnie przez
lokalny proxy Tor SOCKS5 z DNS po stronie proxy (socks5h).

    rdza transport-tor on
    rdza transport-tor auto
    rdza transport-tor on 127.0.0.1:9050
    rdza transport-tor status
    rdza transport-tor test
    rdza transport-tor off
    rdza --tor update        # jednorazowo przez Tora
    rdza --no-tor install x  # jednorazowo wprost HTTPS

Tryby: `tor = false` tylko HTTPS, `tor = true` zawsze Tor,
`tor = auto` Tor, gdy SOCKS odpowiada, inaczej HTTPS. Config
w ~/.rdza/config.rdza:

    transport {
        tor = auto
        socks5 = "127.0.0.1:9050"
        tor_required = false
    }

Nadpisania: RDZA_TOR=1|0|auto, RDZA_TOR_PROXY, RDZA_TOR_REQUIRED=1
oraz flagi --tor/--no-tor/--tor=auto przed komendą. Adresy .onion
zawsze idą przez Tora (http dozwolone tylko dla .onion, np.
`rdza repo add onion http://<adres>.onion/index.json`); zwykłe
http jest odrzucane. `tor_required = true` to fail-closed: bez
działającego Tora pobieranie kończy się błędem, nigdy clearnetem.
Gdy Tor nie działa, błąd mówi wprost, jak go uruchomić (Termux:
pkg install tor, potem tor; albo Orbot, SOCKS zwykle
127.0.0.1:9150). TLS pozostaje włączony. Transport nie tuneluje
zewnętrznych procesów Git.

## ZŁOM — niezależna powłoka (prototyp)

ZŁOM znajduje się w katalogu zlom/ i jest rozwijany jako odrębna powłoka w
Rust. Obecny kod jest wczesnym prototypem parsera poleceń oraz elementów
sender/receiver/protocol/security. Nie jest jeszcze kompletną powłoką
systemową ani gotowym, bezpiecznym kanałem IPC.

ZŁOM nie jest podmodułem RDZA ani COLA. Wspólny kanał wymiany danych i
poleceń (roboczo /swap) pozostaje osobnym przyszłym elementem; jego protokół i
granice bezpieczeństwa trzeba ustalić przed implementacją.

## Układ repozytorium

- src/ — kod programu RDZA.
- translations/ — rejestr tras i dokumentacja interoperacyjności.
- registry/ — indeks pakietów.
- docs/ — dokumentacja techniczna.
- zlom/ — niezależny prototyp powłoki ZŁOM.
- dist/ i releases/ — artefakty i materiały wydań.
- .github/workflows/ i .gitlab-ci.yml — automatyzacja CI.

## Bezpieczeństwo i ograniczenia

Projekt zawiera kontrolę SHA-256 archiwów, walidację ścieżek, odrzucanie
linków symbolicznych/twardych w obsługiwanym przepływie ekstrakcji, opcjonalne
podpisy indeksów Ed25519, kontrolę reverse dependencies, rollback instalacji i
szyfrowanie age. Nie oznacza to sandboxowania wszystkich wejść i skryptów.

Ograniczenia: brak podpisów wydawcy dla każdego archiwum; bezpośrednie
instalacje Git nie mają pełnego pinningu commita i weryfikacji podpisu;
recepty COLA i konfiguracje audytu uruchamiają programy z uprawnieniami
użytkownika; Tor obejmuje żądania HTTP(S) RDZA, nie zewnętrzny Git. Nie
przechowuj kluczy, haseł ani sekretów w repozytorium.

## Dokumentacja

- docs/cola.md — backend COLA.
- docs/backend.md — własne backendy budowania, szablon i przykład.
- docs/rdza-build.md — wspólny interfejs budowania.
- docs/rdza-crypto.md — szyfrowanie plików.
- docs/rdza-audit.md — audyt narzędzi.
- docs/language-interop.md — architektura translacji.
- docs/first-adapter.md — adapter Python → Rust.
- CHANGELOG i CHANGELOG.en.md — historia zmian.

## Licencja

MIT — zobacz LICENSE.

## Integracje z zewnętrznymi programami

Pełna inwentaryzacja backendów budowania, bibliotek, Chimera Linux, Maltego,
Nikto, Metasploit oraz narzędzi forensic wraz ze statusami:
[docs/integrations-and-tools.md](docs/integrations-and-tools.md).


## Automatyczne tłumaczenia (ZLOM)

Ta kopia RDZA mieszka w repo ZLOM w `Programs/rdza/` i zależy od
biblioteki `Translations/` z tego repo. Pakiet aplikacji
z `package.language` python/node/kotlin/c/cpp/ruby (albo
entrypointem o obcym rozszerzeniu) przy `rdza install` jest sam
tłumaczony na Rust, kompilowany rustc do `target/release/` i
`rdza run` uruchamia binarkę. `RDZA_NO_AUTOTRANSLATE=1` przywraca
ścieżkę interpretera. `rdza translate [--from LANG] [--to LANG]
[PLIK] [-o WYJŚCIE]` tłumaczy dowolny plik.

## Obsługa pakietów jak apt/pkg (0.4.0)

    rdza update                     # odświeża listy, cache w ~/.rdza/lists
    rdza upgrade [PAKIET]           # aktualizuje, pomija hold, pin ogranicza wersje
    rdza install [-y] [-s] [--no-recommends] [--reinstall] [--allow-downgrade] PAKIET...
    rdza remove|purge|autoremove    # purge usuwa też konfigurację, autoremove sieroty
    rdza search|show|list [--upgradable]|depends|rdepends|policy|source
    rdza hold|unhold|pin PAKIET [WYMAGANIE]
    rdza download|clean|autoclean|check|build-dep|sbom|completions|moo

Resolver: zależności semver, konflikty, provides (pakiety wirtualne),
recommends domyślnie instalowane, suggests tylko wypisywane, symulacja
`-s`, potwierdzenie `-y`, strażnik downgrade. Baza statusu
`~/.rdza/status.rdza` (jak dpkg status): manual/auto, hold, pin, pliki,
conffiles, checksum. Transakcje z blokadą, dziennikiem journal.rdza
i rollbackiem. Skrypty maintainerów z manifestu (`scripts {
pre_install/post_install/pre_remove }`) tylko za zgodą, z timeoutem 30 s.
Conffiles zachowywane przy aktualizacji, `RDZA_FORCE_CONFNEW=1` nadpisuje.
Repozytoria: wiele rejestrów, priorytety w configu (`priorities {
nazwa = 500 }`), podpisany indeks Ed25519, cache list i archiwów działa
offline, pobieranie planu równolegle. `rdza sbom` wypisuje CycloneDX JSON,
`rdza completions zlom|bash` generuje dopełnianie.

Manifest może deklarować relacje:

    relations {
        conflicts = ["stary-pakiet"]
        provides = ["wirtualny-pakiet"]
        recommends = ["dodatek@^1"]
        suggests = ["mile-widziany"]
    }
    scripts { post_install = "scripts/post.sh" }
    conffiles { files = ["etc/demo.conf"] }

Indeks rejestru może nieść te same pola (`depends`, `conflicts`,
`provides`, `recommends`, `suggests`, `source`) w JSON.

## Instalacja z archiwów

    rdza install ./pakiet.deb
    rdza install ./program-1.2.3.tar.gz
    rdza install -s ./plik.zip        # symulacja: lista plików
    rdza install --prefix ~/opt ./plik.tar.xz
    rdza pack . --format deb          # albo tar.gz

Obsługiwane formaty (wykrywanie po rozszerzeniu i magic bytes):
.deb (czysty Rust: ar, control, data, skrypty preinst/postinst za zgodą),
.tar i .tar.gz/.tgz (czysty Rust), .tar.bz2/.tar.xz/.tar.zst/.tar.lz4
(przez GNU tar), .zip/.jar (unzip albo bsdtar), .7z (7z albo bsdtar),
.rar (unrar albo bsdtar), pojedyncze .gz/.bz2/.xz/.zst/.lz4,
.apk Alpine (tar.gz z .PKGINFO), .apk Android (przechowywany jako archiwum
aplikacji, bez instalacji w Androidzie), .rpm (rpm2cpio+cpio, gdy są w PATH),
.AppImage (kopiowany z +x), .flatpak/.snap (tylko przez flatpak/snapd,
gdy zainstalowane). Brak narzędzia daje jasny błąd z nazwą narzędzia.
Ochrona przed path traversal i symlinkami wychodzącymi poza katalog,
checksum SHA-256 archiwum w statusie, pliki śledzone w status.rdza,
`rdza remove` usuwa pakiet. Nazwa i wersja z metadanych (.deb/.apk/
rdza.rdza) albo nazwy pliku.

## Rozbudowa i moduły z innych programów

Wkompilowane już: Translations (tłumaczenie pakietów), format .rdza,
i18n, TUI. Kandydaci z innych programów Armaniego: ArmaniOS getit
(koncepcja apt=getit, bez kodu Rusta do przeniesienia).
Wspólny crate Programs/common odłożony:
format/i18n/tui istnieją w kopiach w zlom i rdza, scalenie wymaga
decyzji o wersjonowaniu. Pomysły na dalej: delta updates, podpisy
pakietów (nie tylko indeksu), mirror fallback per pakiet, cross-arch
aarch64 przez target w manifeście, reproducible builds, audit podatności
na bazie sbom.

## Polish 0.5.0: snapshoty, bundle offline, keyring, audyty

    rdza snapshot create [NAZWA]    # generacja zestawu w ~/.rdza/snapshots/
    rdza snapshot list|restore <NAZWA> [-y]|delete <NAZWA>
    rdza why <PAKIET>               # ręcznie czy wymagany przez kogo (łańcuch)
    rdza size [PAKIET]              # rozmiar śledzonych plików, największe pierwsze
    rdza bundle export <PLIK.tar.gz> [PAKIETY...]   # sneakernet offline
    rdza bundle import <PLIK> [-y]  # weryfikuje SHA-256, instaluje offline
    rdza key add <PLIK.pub> [--trust full|marginal] [--id ID]
    rdza key list|remove <ID>       # keyring ~/.rdza/keyring.rdza, fingerprint SHA-256
    rdza audit --network            # usługi/demony/porty w pakietach (statycznie)
    rdza audit --licenses           # podsumowanie licencji
    rdza graph [PAKIET] [--dot]     # graf zależności tekst/DOT
    rdza gc [--dry-run] [-y]        # cache: usuwa spoza statusu/indeksu + duplikaty
    rdza apply <PROFIL.rdza> [-y]   # deklaratywnie: install/remove/hold, idempotentnie
    rdza verify [PAKIET]            # śledzone pliki istnieją, sumy gdzie zapisane
    rdza history                    # dziennik transakcji ~/.rdza/audit.log (0600)

Snapshot to kopia `status.rdza` + metadane `snapshot.rdza`; restore
pokazuje diff (+ instaluj, ~ zmiana wersji, - usuń), wymaga `-y` albo
potwierdzenia, brakujące pakiety bierze z cache/indeksu (preflight:
jak czegoś nie ma, nic nie zmienia), zostawia wpis w journal.rdza na
czas operacji. Bundle zawiera archiwa z cache, wycinek indeksu
(`index.json`) i `manifest.rdza` z SHA-256 każdego archiwum; import
najpierw weryfikuje wszystkie sumy, potem instaluje bez sieci.
Klucz publiczny: plik raw/base64/hex albo linia OpenSSH
`ssh-ed25519 AAAA...`; keyring jest używany przy weryfikacji podpisu
indeksu (marginal = akceptowany z ostrzeżeniem), stare
`trusted_keys` w config.rdza dalej działają, a stara forma
`rdza key add <ID> <BASE64>` też. Profil apply:

    packages {
        install = ["app", "core@=1.2.0"]
        remove = ["stary"]
        hold = ["app"]
    }

Dziennik transakcji zapisuje każdą komendę mutującą z timestampem,
ale tylko nazwę komendy i identyfikatory pakietów (allowlista jak
allowlista audytu: bez treści, URL-i z poświadczeniami, kluczy
i sekretów). Skrypty maintainerów: zgoda jak dotąd (model
model zgody: nic nie leci bez jawnej zgody),
timeout 30 s, cwd ograniczone do katalogu pakietu, środowisko tylko
z whitelisty (PATH, HOME, LANG, LC_ALL, TERM, TMPDIR, PREFIX +
RDZA_*), bez odziedziczonych sekretów; twardego limitu pamięci nie
ma (Termux/Android często odrzuca RLIMIT_AS), granicą jest timeout
i zgoda.

Zintegrowane koncepcje: model zgody (nic bez jawnej zgody),
allowlista audytu, RDZA-manager
zlom/{protocol,security} (keyring Ed25519, bundle z checksumami),
iot_defense/iot_catalog (statyczny audyt ekspozycji własnego systemu,
bez sondowania cudzych hostów), ZLOM (audit log 0600, sandbox).
Niezintegrowane kandydatury i powody: P2P LAN sharing (wymaga
projektu protokołu discovery/zgody), delta updates (wymaga wsparcia
po stronie serwera), reproducible builds (wymaga przypięcia środowiska
budowania), kod IoT wprost (Python, zła domena), ArmaniOS getit
(tylko koncepcja, brak kodu Rusta).

## COLA — jeden backend, zwykły program

Backend budowania nazywa się COLA (działa jak dawna OdRdza, ale to
jeden backend o nazwie cola; legacy deskryptor `OdRdza.rdza` jest
czytany tylko jako zgodność konfiguracji). Deskryptor: `Cola.rdza`.

    cola build|test|install|clean|deps|configure|check|package|rebuild [--dir KATALOG]
    cola build
    cola apk build|check|install   # APK przez cargo-apk, przykład examples/cola-apk
    cola chimera                   # Chimera CI: pipeline z bloku chimera w Cola.rdza
    cola maltego export [-o PLIK]  # encje i transformy Maltego grafu pakietów

Program `cola`: binarka Rust `src/bin/cola.rs` (cargo build --release
daje target/release/cola) albo wrapper `scripts/cola` do ~/.local/bin.
Obcy entrypoint (main.py, main.rb, ...) tłumaczy się automatycznie
na Rust przed buildem. Rdzeń Rust, transport Tor/HTTPS jak w RDZA.

## Autopsy

Analiza plików i pakietów: `rdza autopsy analyze <plik|katalog>
[--json]`, `rdza autopsy timeline <katalog>`, `rdza autopsy hash
<plik>`. Typ po magic bytes, SHA-256, entropia, stringi, nagłówki
ELF/PE, zawartość tar/zip/deb, duplikaty po hashu. Szczegóły:
[docs/autopsy.md](docs/autopsy.md).

## Meth

Analiza metadata ELF/PE/APK: `rdza meth analyze <plik> [--json]`,
sekcje z entropią, stringi, importy. Szczegóły:
[docs/meth.md](docs/meth.md).

## Module Registry i Universal FFI

`rdza module search|install|update|publish|sign|verify|list|info` —
biblioteki i artefakty (.rlib/.so/.a/.o/binarka/.rdza) przez SWAPSRV,
podpisy HMAC/Ed25519. `rdza ffi info|call|gen` — wywoływanie .so wg
deskryptora .rdza. Szczegóły: [docs/module-registry.md](docs/module-registry.md).
