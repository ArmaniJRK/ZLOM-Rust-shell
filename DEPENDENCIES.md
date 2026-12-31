# Zależności — co zainstalować przed budowaniem projektu

English: [DEPENDENCIES.en.md](DEPENDENCIES.en.md)

Krótka odpowiedź: do zbudowania wszystkiego wystarczy **Rust (stable,
minimum 1.85 dla RDZA/COLA), linker C i git**. Reszta to narzędzia
opcjonalne do konkretnych funkcji — bez nich programy działają, a
funkcja zgłasza jasny błąd z podpowiedzią instalacji.

## Wymagane do budowania

| Co | Po co | Uwagi |
|---|---|---|
| Rust stable ≥ 1.85 (`rustc` + `cargo`) | wszystkie programy | `rust-toolchain.toml` w repo: kanał `stable`, komponenty `rustfmt` i `clippy`. ZLOM/SWAPSRV deklarują `rust-version = 1.75`, RDZA/COLA 1.85 — całość buduj na ≥ 1.85. COLA po przebudowaniu buduje i testuje bez cargo, ale `rustc` nadal jest potrzebny. |
| Linker C (`cc`/`clang`/`gcc`) | linkowanie binarek Rust | w Termuxie daje go `clang`, na Debianie `build-essential`, na Windows MSVC Build Tools. |
| `git` | pobranie repo, pushe, gałąź w promptcie ZLOM-a, `cola`/`rdza` operacje na repo | bez gita zbudujesz z rozpakowanego zipa. |
| Sieć przy pierwszym buildzie RDZA/COLA | crate'y z crates.io | RDZA jako jedyna ma zależności zewnętrzne: `flate2`, `reqwest` (rustls, bez OpenSSL), `semver`, `serde`, `serde_json`, `sha2`, `tar`, `crossterm`, `base64`, `ed25519-dalek`, `age`, `rpassword` (+ `tempfile` w testach). Wszystkie pozostałe programy mają zero zależności zewnętrznych (tylko własne crate'y z repo: `translations`, `mould`) i budują się offline — tabela per program niżej. |

## Crate'y zewnętrzne per program (z manifestów Cargo.toml)

Niezależność od crate'ów zewnętrznych dotyczy każdego programu
z osobna, nie „platformy" jako całości: RDZA/COLA ma zależności
z crates.io, reszta tylko własne crate'y z tego repo.

| Program | Wersja | Crate'y zewnętrzne | Własne crate'y z repo |
|---|---|---|---|
| ZLOM (`Programs/zlom`) | 0.6.0-alpha.2 | brak | translations, mould |
| RDZA/COLA (`Programs/rdza`) | 0.7.0-alpha.1 | flate2, reqwest (rustls), semver, serde, serde_json, sha2, tar, crossterm, base64, ed25519-dalek, age, rpassword (+ tempfile w testach) | translations, mould |
| Translations | 0.4.0 | brak | — |
| MOULD (`Programs/mould`) | 0.1.1 | brak | translations |
| SWAPSRV (`Programs/swapsrv`) | 0.2.0 | brak | translations, mould |
| CX80 (`Programs/cx80`) | 0.3.0 | brak | translations, mould |
| ZLOM-AI (`Programs/zlom-ai`) | 0.2.2 | brak | translations, mould |
| ZLOM-EDIT/PROC/DB/DEV/USB/CLOVER | 0.1.0 | brak | translations, mould |

## Termux (Android, telefon)

```sh
pkg update
pkg install git rust clang make pkg-config unzip zip python man
```

- `rust` — toolchain; `clang` — linker i kompilator C/C++ do
  tłumaczeń `--run` dla C/C++.
- `make`, `pkg-config` — backendy budowania COLA (make/cmake)
  i deskryptory z `pkg-config`.
- `python` — pluginy Pythona w ZLOM-ie, `py2rust --run`,
  skrypty repo (`scripts/gen-man.py`, konwerter indeksu Termuxa).
- `unzip`/`zip` — paczki z repo, `man` — strony man.

Opcjonalnie, zależnie od funkcji:

```sh
pkg install tor android-tools picocom nodejs ruby
pkg install p7zip unrar zstd xz-utils bzip2 lz4 libarchive
```

- `tor` — transport Tor (ZLOM `tor on`, RDZA `--tor`); alternatywnie
  Orbot. Bez tora działa HTTPS.
- `android-tools` — `adb`/`fastboot` do `android`/`flash` w ZLOM-ie
  i `cola apk install/run`. W Termuxie mogą też działać warianty
  `termux-adb`/`termux-fastboot`.
- `picocom` — terminal serial (`serial open`); zamiennie `minicom`
  albo `screen`.
- `nodejs`, `ruby` — natywne uruchamianie skryptów z shebangiem
  i `node2rust --run` / `ruby2rust --run`. Bez nich auto-tłumaczenie
  na Rust działa dalej.
- Archiwa RDZA: `.deb`, `.tar`, `.tar.gz`, `.zip` obsługuje natywnie;
  `.tar.bz2/.xz/.zst/.lz4` potrzebują dekompresora (`bzip2`,
  `xz-utils`, `zstd`, `lz4`), `.7z` narzędzia `7z` albo `bsdtar`
  (`libarchive`), `.rar` narzędzia `unrar` albo `bsdtar`,
  `.rpm` narzędzi `rpm2cpio` + `cpio` (w Termuxie zwykle niedostępne).
- Heimdall, usb_modeswitch i PuTTY/plink nie ma w indeksie Termuxa —
  budują się ze źródeł przez deskryptory `Programs/rdza/packages/`
  (`rdza install heimdall` itd. po dodaniu indeksu android-tools).

Uwaga: sandbox `--sandbox=full` (bubblewrap) w Termuxie/Androidzie
zwykle nie działa przez SELinux — dostępny jest `limits` i `off`,
a `full` zgłasza jasny błąd zamiast cichego obniżenia.

## Debian / Ubuntu (Linux)

```sh
sudo apt update
sudo apt install build-essential git curl pkg-config unzip zip man-db
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup component add rustfmt clippy
```

- `build-essential` — gcc/g++/make i nagłówki; `curl` — instalator
  rustupa. OpenSSL dev nie jest potrzebny (RDZA używa rustls).
- Rust z apt (`cargo`/`rustc`) bywa za stary na RDZA (≥ 1.85) —
  rustup jest pewniejszą drogą.

Opcjonalnie:

```sh
sudo apt install python3 nodejs ruby tor bubblewrap openssl
sudo apt install adb fastboot heimdall-flash usb-modeswitch putty-tools picocom usbutils
sudo apt install p7zip-full unrar zstd xz-utils bzip2 lz4 libarchive-tools rpm2cpio cpio
sudo apt install cmake ninja-build flatpak snapd
```

- `bubblewrap` — sandbox `full` w ZLOM-ie i RDZA/COLA oraz izolacja
  pluginów natywnych.
- `openssl` (CLI) — podpisy Ed25519 modułów i wydań w RDZA
  (`rdza module sign`, `rdza release sign`).
- `adb`/`fastboot`, `heimdall-flash`, `usb-modeswitch`,
  `putty-tools` (plink), `picocom`, `usbutils` (`lsusb`) — narzędzia Android/serial
  w ZLOM-ie i COLA.
- `cmake`/`ninja-build` — backendy COLA dla projektów C/C++;
  `flatpak`/`snapd` — instalacja `.flatpak`/`.snap` przez RDZA
  (tylko przez ich własne narzędzia).

## Windows

Wsparcie Windows jest **compile-checked, nie testowane na sprzęcie**:
główne programy (ZLOM, RDZA/COLA, Translations, MOULD, SWAPSRV,
CX80, ZLOM-AI) przechodziły `cargo check` dla
`x86_64-pc-windows-gnu` w kolejnych paczkach, ale nikt jeszcze nie
uruchamiał ich na prawdziwym Windows. REPL, skrypty, PATH/PATHEXT i zadania działają
przez WinAPI; **mux, TUI i sandbox degradują jasnym błędem (126)**,
nigdy cicho — to uczciwy limit, nie ukryta awaria.

Zainstaluj:

1. **Visual Studio Build Tools** (darmowe) z obciążeniem
   „Desktop development with C++” — daje linker MSVC i Windows SDK.
   Alternatywnie pełne Visual Studio.
2. **Git for Windows** — git oraz Git Bash (przydatny do skryptów
   `.sh` z repo).
3. **Rust przez rustup** z toolchainem MSVC:

```powershell
winget install Rustlang.Rustup Git.Git Microsoft.VisualStudio.2022.BuildTools
rustup default stable-x86_64-pc-windows-msvc
rustup component add rustfmt clippy
```

Opcjonalnie: Python (`winget install Python.Python.3.12`) do pluginów
i skryptów repo, Node.js i Ruby do natywnych shebangów, Tor Browser
albo osobny `tor` do transportu Tor, Android SDK Platform Tools
(`adb`/`fastboot`) do narzędzi Android. Heimdall, usb_modeswitch
i PuTTY mają własne instalatory Windows; `plink` z PuTTY działa
w `serial plink`.

## Opcjonalne narzędzia per program

| Program | Opcjonalnie | Do czego |
|---|---|---|
| ZLOM | `tor` / Orbot | builtin `tor`, transport SOCKS5 dla komend potomnych |
| ZLOM | `python3` | pluginy Python (Plugin API 2.0) |
| ZLOM | `bubblewrap` (`bwrap`) | sandbox `full`, izolacja pluginów |
| ZLOM | `man` | strony man (builtin `man` działa też bez) |
| ZLOM / COLA | `adb`, `fastboot` (android-tools) | urządzenia, instalacja APK, flash własnego urządzenia |
| ZLOM / COLA | `heimdall` | flash Samsung (download mode, PIT) |
| ZLOM / COLA | `usb_modeswitch`, `lsusb` (usbutils) | przełączanie modemów USB, lista USB |
| ZLOM / COLA | `plink`/`putty`, `picocom`/`minicom`/`screen` | SSH i terminal serial |
| COLA | `e2fsprogs` (mke2fs/debugfs) | tylko obrazy ext4: `cola img --fs ext4`, `rdza install` obrazu ext4; FAT/ISO natywnie |
| COLA | `cargo-apk` + Android SDK/NDK | `cola apk build/check` (APK w Rust); `cola apk install/run` dokłada `adb` |
| COLA | `make`, `cmake` (+ `ninja`), `npm`/`node`, `gradle`, `python3` | backendy budowania cudzych projektów |
| RDZA | `bzip2`, `xz`, `zstd`, `lz4` | archiwa `.tar.bz2/.xz/.zst/.lz4` i pojedyncze pliki |
| RDZA | `7z`/`bsdtar`, `unrar`/`bsdtar` | archiwa `.7z`, `.rar` |
| RDZA | `rpm2cpio` + `cpio` | instalacja `.rpm` |
| RDZA | `flatpak`, `snap` | instalacja `.flatpak`, `.snap` |
| RDZA | `openssl` (CLI) | podpisy modułów i wydań Ed25519 |
| RDZA | `tor` | transport Tor repozytoriów (`.onion` zawsze przez Tor) |
| Translations | `python3`, `node`, `ruby`, `cc`, `c++` | `--run` dla celu py/node/ruby/c/cpp; cel Rust i MOULD potrzebują `rustc`/`mouldc`; Kotlin `--run` zgłasza jasny błąd (brak runtime'u) |
| MOULD | `rustc` | `mouldc build/run` kompiluje przez Rust |
| SWAPSRV | `rustc` | walidacja/kompilacja modułów MOULD przed publikacją |
| CX80 | `rustc`, `zlom-ai` w PATH | wykonanie przez kompilację do Rusta; strażnik `--require-ai` wymaga zlom-ai |
| ZLOM-AI | `cargo`/`cola`, `clamscan`, `auditctl`, Wazuh, OpenDKIM | testy modułów i audyt bezpieczeństwa; brak narzędzia = SKIP, nie porażka; ollama opcjonalnie tylko loopback |
| ZLOM-EDIT/PROC/DB/DEV/USB | `git` (dev), narzędzia systemowe per funkcja | brak narzędzia = jasny błąd funkcji, program działa |
| ZLOM-CLOVER | brak | gra demo offline, wirtualne kredyty |
| repo (dev) | `gh`, `glab` | tworzenie release'ów na GitHubie/GitLabie |
| repo (dev) | `python3` | `scripts/gen-man.py`, `scripts/termux-to-rdza-index.py` |

## Szybki start

Termux:

```sh
pkg install git rust clang make pkg-config unzip python
git clone <repo> ZLOM-Rust-shell
cd ZLOM-Rust-shell
cola test --offline   # po pierwszym zbudowaniu COLA; wcześniej: cargo test w każdym projekcie
```

Debian:

```sh
sudo apt install build-essential git curl pkg-config
# rustup jak wyżej, potem:
git clone <repo> ZLOM-Rust-shell
cd ZLOM-Rust-shell/Programs/zlom && cargo build --release
```
