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
- **OdRdza** — konfigurowalny backend budowania, testowania
i pakowania projektów. Nie jest menedżerem pakietów ani translatorem.
- **ZŁOM** — niezależny projekt powłoki systemowej w Rust.
Obecnie prototyp w katalogu `zlom/`, niezależny od RDZA/OdRdza.

Repozytorium nazywa się RDZA-manager, ale Cargo definiuje pakiet i binarium
jako rdza, wersję 0.3.0, Rust Edition 2021 i minimalny Rust 1.85. Nazwa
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
    rdza repo list|add|remove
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
- Opcjonalne podpisy indeksu Ed25519 i zarządzanie zaufanymi kluczami.
- Wymuszanie podpisów przez require_signatures = true w bloku rdza w ~/.rdza/config.rdza.
- Wykrywanie cykli zależności, kontrola reverse dependencies i transakcyjny
rollback.
- Wymagania hosta mogą deklarować tools, runtimes i libraries. Programy są
sprawdzane w PATH, biblioteki przez pkg-config; RDZA nie instaluje
automatycznie systemowych bibliotek hosta.

Podpis indeksu i suma archiwum to różne mechanizmy. Aktualna implementacja
weryfikuje podpis indeksu, nie podpis wydawcy każdego archiwum. Bez wymuszenia
podpisów indeks bez podpisu może być akceptowany z ostrzeżeniem.

### TUI i profile

Polecenie rdza tui (alias rdza ui) uruchamia interaktywny menedżer w stylu
aptitude: przeglądanie rejestru i pakietów lokalnych, filtrowanie,
odświeżanie, instalacja i usuwanie po potwierdzeniu.

Skróty: ↑/↓ lub j/k — wybór; / — wyszukiwanie; Tab — wszystkie/zainstalowane;
i — instalacja; d — usuwanie; R — odświeżenie; q — wyjście.

Profile .rdza definiują zestawy pakietów instalowane wspólnie. Przykład
znajduje się w dokumentacji i konfiguracjach projektu.

## Backendy budowania i OdRdza

Wspólne polecenie rdza build wykrywa backend lub pozwala wskazać go przez
--system. Obsługiwane ścieżki integracji obejmują Cargo, CMake, Make, npm,
Python, Gradle/Kotlin i OdRdza. Dostępność zależy od narzędzi i konfiguracji
hosta.

OdRdza jest konfigurowalnym backendem cyklu życia projektu opisanym w pliku
OdRdza.rdza. Akcje:

    rdza odrdza deps
    rdza odrdza configure
    rdza odrdza build
    rdza odrdza test
    rdza odrdza check
    rdza odrdza install
    rdza odrdza package
    rdza odrdza clean
    rdza odrdza rebuild

Recepta określa wymagane narzędzia/biblioteki oraz programy, argumenty,
katalog roboczy i środowisko kroków. Programy są uruchamiane bez pośrednictwa
powłoki; katalog roboczy musi pozostać w projekcie. OdRdza nie instaluje
pakietów systemowych. Plik OdRdza.rdza jest wykonywalną receptą, a nie
sandboxem — uruchamiaj wyłącznie zaufane definicje.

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

## Transport Tor

RDZA może kierować własne żądania HTTP(S) do indeksów i archiwów przez lokalny
proxy Tor SOCKS5 z DNS po stronie proxy.

    rdza transport-tor on
    rdza transport-tor on socks5h://127.0.0.1:9050
    rdza transport-tor status
    rdza transport-tor test
    rdza transport-tor off

Wymaga działającej usługi Tor. Ustawienie jest zapisywane w
~/.rdza/config.rdza; RDZA_TOR_PROXY może nadpisać adres proxy. TLS pozostaje
włączony. Transport nie tuneluje zewnętrznych procesów Git.

## ZŁOM — niezależna powłoka (prototyp)

ZŁOM znajduje się w katalogu zlom/ i jest rozwijany jako odrębna powłoka w
Rust. Obecny kod jest wczesnym prototypem parsera poleceń oraz elementów
sender/receiver/protocol/security. Nie jest jeszcze kompletną powłoką
systemową ani gotowym, bezpiecznym kanałem IPC.

ZŁOM nie jest podmodułem RDZA ani OdRdza. Wspólny kanał wymiany danych i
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
recepty OdRdza i konfiguracje audytu uruchamiają programy z uprawnieniami
użytkownika; Tor obejmuje żądania HTTP(S) RDZA, nie zewnętrzny Git. Nie
przechowuj kluczy, haseł ani sekretów w repozytorium.

## Dokumentacja

- docs/odrdza.md — backend OdRdza.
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
(koncepcja apt=getit, bez kodu Rusta do przeniesienia), komunikator
dyskretny (Python, książka adresowa i Przypał nie pasują do menedżera
pakietów), Przypał (Python). Wspólny crate Programs/common odłożony:
format/i18n/tui istnieją w kopiach w zlom i rdza, scalenie wymaga
decyzji o wersjonowaniu. Pomysły na dalej: delta updates, podpisy
pakietów (nie tylko indeksu), mirror fallback per pakiet, cross-arch
aarch64 przez target w manifeście, reproducible builds, audit podatności
na bazie sbom.
