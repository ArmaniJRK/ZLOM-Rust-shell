# Assety release ARM64

English: [arm64-release.en.md](arm64-release.en.md)

ZLOM ma dwa assety ARM64, budowane jednym skryptem
`scripts/build-arm64-release.sh`. Nie są wymienne: binarki
`linux-aarch64` linkują się z glibc i nie działają w Termuxie
(bionic), a binarki `termux-aarch64` nie działają na zwykłym
Linuxie ARM64.

| Asset | Cel | Triple Rusta | Gdzie się buduje |
|---|---|---|---|
| `zlom-<wersja>-termux-aarch64.tar.gz` | Termux na telefonie aarch64 | `aarch64-linux-android` | natywnie na telefonie |
| `zlom-<wersja>-linux-aarch64.tar.gz` | Linux ARM64 | `aarch64-unknown-linux-gnu` | natywnie na aarch64 albo cross z x86_64 |

`<wersja>` domyślnie pochodzi z `Programs/zlom/Cargo.toml`
(np. `0.6.0-alpha.1`); nadpisuje ją `--version`.

W środku każdego tarballa jest katalog `zlom-<wersja>-<cel>/`
z binarkami `zlom rdza cola swapsrv mouldc translate`
(ten sam rdzeń co asset `linux-x86_64`), stronami `man/`,
`install.sh`, `LICENSE` i `BUILD-INFO.txt` (cel, triple, host,
wersje rustc/cargo, data buildu). Opcja
`--with-translations-pairs` dokłada 56 programów
język2język z Translations i ich strony man.

## Budowanie na telefonie (Termux)

```sh
pkg install rust
bash scripts/build-arm64-release.sh --target termux-aarch64
```

Bez `--target` skrypt sam wykrywa Termux aarch64 (`auto`).
Assety lądują w `dist/arm64/` (nadpisuje `--out`).

## Budowanie Linux ARM64 (cross z x86_64)

Potrzebne: rustup z targetem i cross-linker.

```sh
rustup target add aarch64-unknown-linux-gnu
# Debian/Ubuntu:
sudo apt install gcc-aarch64-linux-gnu
bash scripts/build-arm64-release.sh --target linux-aarch64
```

Inny linker: `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=...`.
Na maszynie Linux aarch64 ten sam cel buduje się natywnie, bez
cross-linkera. `--target all` buduje cele możliwe na danym
hoście i pomija niemożliwe z komunikatem (na desktopie pominie
termux-aarch64, na telefonie linux-aarch64). `--dry-run`
pokazuje plan i braki toolchaina, nic nie budując. Skrypt nie
udaje buildu termux-aarch64 z desktopu: wymagałby Android NDK
i nie byłby assetem Termuxa.

Inne opcje: `--offline` (cargo bez sieci), `--no-strip`,
`--help`.

## Sumy kontrolne

Obok tarballi w katalogu wynikowym:

- `zlom-<wersja>-<cel>.tar.gz.sha256` — suma jednego assetu,
- `SHA256SUMS.txt` — sumy wszystkich assetów w katalogu
  (odświeżany przy każdym buildzie, więc po zbudowaniu obu
  celów na dwóch maszynach połącz wpisy z obu plików).

Weryfikacja przed instalacją:

```sh
sha256sum -c zlom-<wersja>-<cel>.tar.gz.sha256
# albo wszystkie naraz:
sha256sum -c SHA256SUMS.txt
```

Do release dołączaj tarball razem z jego `.sha256`
i `SHA256SUMS.txt`.

## Instalacja

```sh
tar xzf zlom-<wersja>-<cel>.tar.gz
cd zlom-<wersja>-<cel>
./install.sh
```

`install.sh` kopiuje binarki do `$PREFIX/bin` w Termuxie albo
`~/.local/bin` na Linuxie (nadpisuje `ZLOM_INSTALL_DIR`),
a strony man do odpowiedniego `share/man/man1`. Odmawia
instalacji assetu niezgodnego z architekturą/środowiskiem
(np. linux-aarch64 w Termuxie); wymusza to
`ZLOM_FORCE_INSTALL=1`, na własną odpowiedzialność.
Sprawdzenie: `zlom --version; rdza -h; cola -h`.

## CI

`.gitlab-ci.yml` (workflow nadal `when: never` — brak minut
GitLaba, nic się nie uruchamia do czasu włączenia CI):

- macierz `testy-platformy` ma wpis `linux-aarch64`
  (`cargo check --target aarch64-unknown-linux-gnu`),
- job `build-arm64-linux` (macierz `CEL: [linux-aarch64]`)
  cross-kompiluje asset na runnerze x86_64
  (`gcc-aarch64-linux-gnu` + rustup target) i publikuje
  tarball, `.sha256` i `SHA256SUMS.txt` jako artifacts;
  startuje na tagu albo ręcznie z main,
- job `build-arm64-termux` (macierz `CEL: [termux-aarch64]`)
  jest przygotowany pod własny runner z Termuxa
  (tag `termux-aarch64`, tylko ręcznie na tagu). Bez takiego
  runnera asset termux buduje się na telefonie i dołącza do
  release ręcznie.

W repo nie ma `.github/workflows`, więc assetów ARM64 nie
buduje GitHub Actions; gdyby workflow powstał, odpowiednikiem
jest job na `ubuntu-latest` z tymi samymi krokami co
`build-arm64-linux`.

## Stan weryfikacji

Skrypt przeszedł `bash -n`, `--help` i `--dry-run` dla obu
celów oraz test pakowania (tarball, sumy, `install.sh`) na
atrapie cargo. Prawdziwy cross-build linux-aarch64 i build na
telefonie nie zostały jeszcze wykonane w tym środowisku
(brak cross toolchaina na maszynie budującej), więc pierwsze
assety ARM64 wymagają zbudowania i uruchomienia na docelowym
urządzeniu przed publikacją jako przetestowane.
