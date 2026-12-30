# Audyt bezpieczeństwa RDZA/COLA — 2026-12-30

Zakres: `Programs/rdza` (binarki `rdza` i `cola`): ekstrakcja archiwów,
skrypty maintainerów, podpisy indeksu Ed25519 i keyring, transport
TLS/Tor, sekrety i uprawnienia plików, wstrzykiwanie poleceń w
backendach/deskryptorze, traversal przy install/remove/purge,
panic/DoS na spreparowanych manifestach/archiwach, `unsafe`.

Metoda: przegląd kodu, sondy (m.in. próba zapisu poza katalogiem w
trybie sandbox `full`) i testy regresji. Wynik testów na końcu.

## Sandbox skryptów i buildów (wybór użytkownika)

Skrypty maintainerów, kroki deskryptora COLA, backendy builda RDZA,
delegacja builda w `cola` (cargo/make), narzędzia APK, kompilacja
auto-translate (rustc) i moduły audytu działają w sandboxie:

    rdza --sandbox=full install <pakiet>
    rdza install --sandbox=limits <pakiet>
    cola --sandbox=off build

Kolejność: flaga `--sandbox` > `RDZA_SANDBOX` > config > domyślnie
`limits`. Config `~/.rdza/config.rdza`:

    sandbox {
        mode = "limits"
    }

| Tryb | Co daje | Czego NIE daje |
| --- | --- | --- |
| `full` | Linux + bubblewrap (`bwrap` w PATH): namespace'y user/mount/pid/net/ipc/uts/cgroup, root read-only, zapis tylko katalog projektu/pakietu i `/tmp`, brak sieci, czyste środowisko (allowlista), filtr seccomp (denylista syscalli administracyjnych, EPERM), timeout z zabijaniem całej grupy procesów, rlimity CPU/pliku/core | Nie jest VM; jądro hosta jest wspólne. Zapisywalny jest cały katalog projektu, więc build może zniszczyć projekt. Cache w `$HOME` (np. `~/.cargo`) jest read-only — buildy wymagające zapisu tam padną; przenieś cache do projektu albo świadomie wybierz `limits` |
| `limits` (domyślny) | Allowlista zmiennych środowiskowych (sekrety, `LD_*`, `GIT_SSH*` odrzucane), timeout z zabijaniem grupy procesów, rlimity CPU/rozmiaru pliku/core, limit otwartych plików | **Brak izolacji filesystemu i sieci** — proces widzi cały dysk i sieć jak użytkownik. Brak limitu pamięci (RLIMIT_AS celowo pominięty: Termux/Android często go odrzuca, a buildy go przekraczają) |
| `off` | Nic — jawny wybór użytkownika: pełne środowisko, brak rlimitów i timeoutu sandboxa | Wszystko powyżej |

`full` nigdy nie schodzi cicho do słabszego trybu: przed uruchomieniem
robi próbę (probe) tego samego sandboxa na `/bin/true`; gdy się nie
uda (brak `bwrap`, zablokowane user namespace'y, nieznana architektura
seccomp), polecenie **nie jest uruchamiane** i wraca jasny błąd
`sandbox=full is unavailable ... NOT run ... no silent downgrade`.

Platformy uczciwie:

- Linux: `full` działa, gdy jest `bwrap` i dozwolone user namespace'y.
  W kontenerach bez możliwości montowania `/proc` używany jest pusty
  tmpfs na `/proc` (nadal pełne namespace'y; narzędzia wymagające
  `/proc` mogą paść).
- Termux/Android: user namespace'y zwykle zablokowane, `bwrap` nie ma
  w standardzie — `full` kończy się błędem (bez downgrade), realny jest
  `limits`. To ograniczenie platformy, nie obietnica izolacji.
- macOS/Windows: `full` niedostępny (błąd, bez downgrade); `limits`
  daje allowlistę env i timeout (rlimity tylko Unix).

Wyjątek: komendy cargo w `cola`, które nie są buildem (`run`, `login`,
`logout`, `publish`, `search`, `owner`, `yank`), działają normalnie,
gdy tryb pochodzi z configu/domyślnego. Jawne `--sandbox` przy nich
jest błędem zamiast cichego ignorowania. `rdza run` uruchamia
zainstalowaną aplikację użytkownika — to nie build i nie jest
sandboxowane.

Zgoda na skrypty maintainerów jest osobna od potwierdzenia instalacji:
prompt albo `RDZA_ALLOW_SCRIPTS=1`. Samo `RDZA_YES=1` (potwierdzenie
instalacji) **nie** zezwala już na skrypty. Odmowa zgody pomija skrypt;
instalacja może przejść bez niego (pakiet może być niekompletny).

## Znaleziska i naprawy

### Krytyczne / wysokie (naprawione)

1. Traversal nazwy pakietu z indeksu: wpis wybrany przez `provides`
   mógł mieć nazwę `../../...`, która trafiała do `package_dir`,
   nazwy pliku cache i ścieżek remove — zapis/kasowanie poza
   `~/.rdza`. Teraz każdy wpis indeksu (świeży, z cache, bundle) jest
   walidowany: nazwa, wersja semver, SHA-256 (64 hex), URL, nazwy
   zależności i relacji.
2. Traversal w bundle: manifest bundle nie walidował `name`,
   `version`, `file`, SHA; `file` służył do odczytu i zapisu w cache.
   Teraz `file` to pojedyncza nazwa pliku `.tar.gz`, nazwa/wersja/SHA
   walidowane, rozmiar bundle ograniczony.
3. Cache indeksu omijał podpisy: `cached_index()` akceptował dowolny
   JSON z `lists/` bez weryfikacji Ed25519, także przy
   `require_signatures=true`. Teraz cache podlega tej samej polityce
   co świeży indeks; nazwa repozytorium walidowana przed użyciem jako
   nazwa pliku.
4. Błąd podpisu mógł być zamaskowany sukcesem innego repozytorium.
   Teraz błąd parsowania/podpisu to twardy błąd; tylko niedostępność
   sieci pozwala na fallback.
5. Downgrade transportu przez redirect: walidowany był tylko URL
   początkowy; reqwest mógł przejść HTTPS→HTTP albo onion→clearnet.
   Teraz każdy redirect (max 5) musi przejść tę samą walidację;
   URL-e z credentialami, whitespace/control/backslash odrzucane;
   proxy Tor bez credentiali/ścieżek, port != 0, bez echa surowej
   wartości w błędach.
6. Ekstrakcja archiwów podążała za symlinkami: tar przez
   `Archive::unpack`, formaty zewnętrzne walidowane dopiero po
   ekstrakcji (symlink + zapis przez niego przed walidacją), wpisy
   device/FIFO/socket, setuid/setgid/sticky, duplikaty, bomby
   liczby wpisów/rozmiaru, dekompresja jednopplikowa bez limitu w
   pamięci. Teraz: własny bezpieczny ekstraktor tar (tylko pliki i
   katalogi; linki/device/FIFO odrzucane; limity 100k wpisów,
   1 GiB/plik, 2 GiB łącznie; bity setuid/setgid/sticky zdejmowane),
   tar.bz2/xz/zst/lz4 strumieniowane przez dekompresor do tego
   ekstraktora, własny ekstraktor ZIP/JAR/APK (stored+deflate,
   ZIP64, CRC-32, odrzuca szyfrowane/link/traversal/duplikaty),
   7z/RAR preferują `bsdtar` (secure extraction), fallback
   `7z`/`unrar` tylko po preflight listingu odrzucającym traversal i
   linki, RPM z preflight `rpm2cpio | cpio -itv` i
   `--no-absolute-filenames`, dekompresja jednopplikowa strumieniowa
   z limitem.
7. `.deb`: nazwa członka ar trafiała do ścieżki temp (`../` = zapis
   poza celem), katalog control był wewnątrz celu data (data.tar mógł
   nadpisać `postinst`). Teraz allowlista członków, stałe nazwy temp,
   control w osobnym katalogu temp poza data.
8. Traversal w manifeście: `conffiles` łączone bez walidacji ze
   ścieżkami pakietów; `application.bin` z `../` mógł nadpisać
   `target/release/<bin>`; nazwy runtime/tool/library z `-` na
   początku = wstrzykiwanie opcji (pkg-config wołany teraz z `--`).
   Manifest waliduje conffiles, scripts, bin, entrypoint, runtime,
   tools/runtimes/libraries i relacje; rozmiar manifestu max 1 MiB.
9. Zgoda na skrypty: `RDZA_YES=1` zezwalało też na skrypty
   maintainerów; timeout zabijał tylko bezpośrednie dziecko. Teraz
   osobna zgoda (patrz wyżej) i sandbox z zabijaniem grupy procesów.
10. Git: brak `--`, submoduły, prompt terminala, host SCP z `-` =
    wstrzykiwanie opcji ssh, credentiale w URL. Teraz walidacja URL
    (tylko https/ssh/git@host:path, bez credentiali),
    `--no-recurse-submodules`, `--`, `GIT_TERMINAL_PROMPT=0`,
    `GIT_CONFIG_NOSYSTEM=1`.
11. Prefetch zapisywał pobrane bajty do cache przed weryfikacją
    SHA-256, nieograniczona liczba wątków, nazwa pliku z
    niezwalidowanej nazwy/wersji. Teraz walidacja, chunki po 8
    wątków, SHA przed zapisem, zapis prywatny atomowy.

### Średnie (naprawione)

12. Pliki stanu (config, keyring, status, history, audit log)
    miały domyślne uprawnienia i podążały za symlinkami przy
    zapisie/dopisywaniu. Teraz `RDZA_HOME` 0700, zapisy prywatne
    atomowe 0600 (rename zastępuje symlink), dopisywanie odmawia przy
    symliku, URL-e w błędach/logach bez userinfo/query/fragment,
    argumenty z token/password/secret/api-key redagowane w logach.
13. DoS parserów: parser formatu `.rdza` rekurencyjnie bez limitu
    głębokości (stack overflow na spreparowanym manifeście/configu),
    brak limitu rozmiaru dokumentu. Teraz głębokość max 32, źródło
    max 16 MiB; parser wyrażeń translation_ir: głębokość max 128,
    wejście max 1 MiB. Limity rozmiarów też dla keyring (1 MiB),
    klucza (64 KiB), bundle (512 MiB), analizy autopsy/meth
    (512 MiB), listingu archiwów (16 MiB) i wyjścia modułów audytu
    (1 MiB, timeout 30 s, sandbox).
14. `autopsy` podążał za symlinkowanymi katalogami (cykle, wyjście
    poza drzewo); `walk_files` listował symlinki (pack/status mógł
    pójść np. w `~/.ssh`); `copy_tree` bez limitu głębokości. Teraz
    bez podążania za symlinkami, limity głębokości/liczby.
15. Klucz OpenSSH Ed25519: brano ostatnie 32 bajty dowolnego bloba.
    Teraz ścisła walidacja struktury; weryfikacja `verify_strict`.
16. Podpis indeksu v2: opcjonalne pola `repository` i `expires_at`
    wiążą podpis z repozytorium i terminem ważności (payload
    `rdza-index-v2\0<repo>\0<expires>\0<packages-json>`); v1
    (sam packages JSON) dalej akceptowany dla zgodności.

## Ryzyka resztkowe (świadome, udokumentowane)

- Bez `require_signatures=true` indeks bez podpisu jest akceptowany z
  ostrzeżeniem. Podpis v1 nie ma terminu ani wiązania z repo — stary
  podpisany indeks da się odtworzyć (replay). Nie ma podpisu wydawcy
  per archiwum; integralność archiwum to SHA-256 z indeksu.
- Instalacje z Git nie są przypięte do commita ani podpisane.
- Recepty builda (Cola.rdza, Makefile, Cargo build.rs, skrypty
  backendu) to wykonywalny kod. Sandbox ogranicza skutki, ale nie
  czyni niezaufanej recepty bezpieczną — zwłaszcza `limits`/`off`.
- Fallback 7z/rar przez zewnętrzne narzędzia: preflight listingu
  odrzuca traversal/link, ale różnice parsera listingu i ekstraktora
  to resztkowe ryzyko; `bsdtar` jest preferowany.
- Lokalny atakujący z zapisem do `RDZA_HOME` nadal może podmienić
  stan; uprawnienia 0700/0600 chronią przed innymi użytkownikami,
  nie przed kompromitacją tego samego konta.
- Moduł crypto (age) był w porządku: passphrase bez echa, wyjście
  0600, brak nadpisywania, brak logowania passphrase.

## `unsafe`

Jedyny nowy `unsafe` to `src/sandbox.rs` (Unix): `pre_exec` z
async-signal-safe `setpgid`/`setrlimit`/`getrlimit`/`dup2`/`fcntl`
oraz `kill` grupy procesów przy timeoutcie, z komentarzami safety.
Poza tym w kodzie nie ma `unsafe` (tylko słowo w stringach/komentarzach).

## Testy

- `cargo test` nie działa na tej maszynie: cargo/rustc 1.75.0,
  `Cargo.lock` v4 (`lock file version 4 requires -Znext-lockfile-bump`),
  a `Cargo.toml` wymaga Rust 1.85. To ograniczenie toolchaina, nie
  wynik testów.
- Standalone `rustc --test` (1.75): biblioteka rdza + Translations +
  stub tempfile: **35/35 testów OK**, w tym nowe testy sandboxa
  (parsowanie trybów i flag, allowlista env odrzuca sekrety/`LD_*`,
  `full` niedostępny = jasny błąd bez downgrade, `limits` działa i
  timeout zabija) oraz formatu (głębokie zagnieżdżenie odrzucane).
- Sonda `full` na tej maszynie: po fallbacku `/proc` probe przeszedł,
  zapis w katalogu projektu działa, zapis do `$HOME` odrzucony
  (read-only), plik ucieczki nie powstał. Wcześniej, gdy probe padał
  na montowaniu `/proc`, zwracany był błąd bez downgrade — zgodnie z
  projektem.
- Binarka `cola` zbudowana standalone rustc: `cola --sandbox=limits
  build` nie przecieka `MY_SECRET_TOKEN` do kroku, `--sandbox=full
  build` działa, `--sandbox=banana` i `--sandbox=full publish` to
  jasne błędy.
- Nowe testy regresji w `src/main.rs`/`src/polish.rs` (traversal
  nazwy z indeksu, bundle, deb, zip-slip, tar link/setuid, URL/git,
  conffiles/bin) są napisane, ale **nieuruchomione**: binarka `rdza`
  wymaga crate'ów (reqwest, serde, tar, flate2, ed25519-dalek...),
  których standalone rustc tu nie ma. `src/main.rs` przeszedł
  sprawdzenie składni/typów rustc do poziomu brakujących crate'ów;
  wykryte przy tym realne błędy (format string w usage,
  `rsplit_whitespace`, typy ścieżek deb) naprawiono.
- Przy okazji naprawiono dwa wcześniej zepsute testy biblioteki:
  brakujący wrapper `read_descriptor` (testy się nie kompilowały) i
  test chimera z assignmentami w jednej linii (parser wymaga
  osobnych linii) — oba padały niezależnie od tego audytu.
