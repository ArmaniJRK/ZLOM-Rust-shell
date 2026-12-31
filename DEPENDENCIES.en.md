# Dependencies — what to install before building the project

Polski: [DEPENDENCIES.md](DEPENDENCIES.md)

Short answer: building everything needs only **Rust (stable, at
least 1.85 for RDZA/COLA), a C linker and git**. Everything else is
optional tooling for specific features — without it the programs
still run and the feature reports a clear error with an install hint.

## Required to build

| What | Why | Notes |
|---|---|---|
| Rust stable ≥ 1.85 (`rustc` + `cargo`) | every program | `rust-toolchain.toml` in the repo: `stable` channel, `rustfmt` and `clippy` components. ZLOM/SWAPSRV declare `rust-version = 1.75`, RDZA/COLA 1.85 — build the whole tree on ≥ 1.85. Once rebuilt, COLA builds and tests without cargo, but `rustc` is still required. |
| C linker (`cc`/`clang`/`gcc`) | linking Rust binaries | `clang` on Termux, `build-essential` on Debian, MSVC Build Tools on Windows. |
| `git` | cloning the repo, pushes, git branch in the ZLOM prompt, `cola`/`rdza` repo operations | an unpacked zip builds without git. |
| Network on the first RDZA/COLA build | crates.io dependencies | RDZA is the only program with external dependencies: `flate2`, `reqwest` (rustls, no OpenSSL), `semver`, `serde`, `serde_json`, `sha2`, `tar`, `crossterm`, `base64`, `ed25519-dalek`, `age`, `rpassword` (+ `tempfile` for tests). Every other program has zero external dependencies (only this repo's own crates: `translations`, `mould`) and builds offline — per-program table below. |

## External crates per program (from Cargo.toml manifests)

Freedom from external crates holds per program, not for the
"platform" as a whole: RDZA/COLA has crates.io dependencies, the
rest only this repo's own crates.

| Program | Version | External crates | Own crates from this repo |
|---|---|---|---|
| ZLOM (`Programs/zlom`) | 0.6.0-alpha.2 | none | translations, mould |
| RDZA/COLA (`Programs/rdza`) | 0.7.0-alpha.1 | flate2, reqwest (rustls), semver, serde, serde_json, sha2, tar, crossterm, base64, ed25519-dalek, age, rpassword (+ tempfile in tests) | translations, mould |
| Translations | 0.4.0 | none | — |
| MOULD (`Programs/mould`) | 0.1.1 | none | translations |
| SWAPSRV (`Programs/swapsrv`) | 0.2.0 | none | translations, mould |
| CX80 (`Programs/cx80`) | 0.3.0 | none | translations, mould |
| ZLOM-AI (`Programs/zlom-ai`) | 0.2.2 | none | translations, mould |
| ZLOM-EDIT/PROC/DB/DEV/USB/CLOVER | 0.1.0 | none | translations, mould |

## Termux (Android, phone)

```sh
pkg update
pkg install git rust clang make pkg-config unzip zip python man
```

- `rust` — toolchain; `clang` — linker and C/C++ compiler for
  translation `--run` to C/C++.
- `make`, `pkg-config` — COLA build backends (make/cmake) and
  descriptors using `pkg-config`.
- `python` — ZLOM Python plugins, `py2rust --run`, repo scripts
  (`scripts/gen-man.py`, the Termux index converter).
- `unzip`/`zip` — repo packages, `man` — man pages.

Optional, depending on the feature:

```sh
pkg install tor android-tools picocom nodejs ruby
pkg install p7zip unrar zstd xz-utils bzip2 lz4 libarchive
```

- `tor` — Tor transport (ZLOM `tor on`, RDZA `--tor`); Orbot works
  too. HTTPS works without Tor.
- `android-tools` — `adb`/`fastboot` for ZLOM `android`/`flash` and
  `cola apk install/run`. The `termux-adb`/`termux-fastboot`
  variants are recognised too.
- `picocom` — serial terminal (`serial open`); `minicom` or `screen`
  work as well.
- `nodejs`, `ruby` — native shebang scripts and `node2rust --run` /
  `ruby2rust --run`. Auto-translation to Rust works without them.
- RDZA archives: `.deb`, `.tar`, `.tar.gz`, `.zip` are native;
  `.tar.bz2/.xz/.zst/.lz4` need a decompressor (`bzip2`, `xz-utils`,
  `zstd`, `lz4`), `.7z` needs `7z` or `bsdtar` (`libarchive`),
  `.rar` needs `unrar` or `bsdtar`, `.rpm` needs `rpm2cpio` + `cpio`
  (usually unavailable on Termux).
- Heimdall, usb_modeswitch and PuTTY/plink are not in the Termux
  index — they build from source via the `Programs/rdza/packages/`
  descriptors (`rdza install heimdall` etc. after adding the
  android-tools index).

Note: the `--sandbox=full` sandbox (bubblewrap) usually does not work
on Termux/Android because of SELinux — `limits` and `off` are
available, and `full` reports a clear error instead of silently
downgrading.

## Debian / Ubuntu (Linux)

```sh
sudo apt update
sudo apt install build-essential git curl pkg-config unzip zip man-db
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup component add rustfmt clippy
```

- `build-essential` — gcc/g++/make and headers; `curl` — the rustup
  installer. OpenSSL dev packages are not needed (RDZA uses rustls).
- Rust from apt (`cargo`/`rustc`) is often too old for RDZA (≥ 1.85)
  — rustup is the safer route.

Optional:

```sh
sudo apt install python3 nodejs ruby tor bubblewrap openssl
sudo apt install adb fastboot heimdall-flash usb-modeswitch putty-tools picocom usbutils
sudo apt install p7zip-full unrar zstd xz-utils bzip2 lz4 libarchive-tools rpm2cpio cpio
sudo apt install cmake ninja-build flatpak snapd
```

- `bubblewrap` — the `full` sandbox in ZLOM and RDZA/COLA and native
  plugin isolation.
- `openssl` (CLI) — Ed25519 module and release signing in RDZA
  (`rdza module sign`, `rdza release sign`).
- `adb`/`fastboot`, `heimdall-flash`, `usb-modeswitch`,
  `putty-tools` (plink), `picocom`, `usbutils` (`lsusb`) — Android
  and serial tooling in ZLOM and COLA.
- `cmake`/`ninja-build` — COLA backends for C/C++ projects;
  `flatpak`/`snapd` — `.flatpak`/`.snap` installs through RDZA
  (only via their own tools).

## Windows

Windows support is **compile-checked, not hardware-tested**: the
main programs (ZLOM, RDZA/COLA, Translations, MOULD, SWAPSRV, CX80,
ZLOM-AI) have passed `cargo check` for `x86_64-pc-windows-gnu` in
successive packages, but nobody has run them on real Windows yet. The REPL, scripts, PATH/PATHEXT and
jobs go through WinAPI; **mux, TUI and the sandbox degrade with a
clear error (126)**, never silently — an honest limit, not a hidden
failure.

Install:

1. **Visual Studio Build Tools** (free) with the
   "Desktop development with C++" workload — provides the MSVC linker
   and the Windows SDK. Full Visual Studio works too.
2. **Git for Windows** — git plus Git Bash (handy for the repo's
   `.sh` scripts).
3. **Rust via rustup** with the MSVC toolchain:

```powershell
winget install Rustlang.Rustup Git.Git Microsoft.VisualStudio.2022.BuildTools
rustup default stable-x86_64-pc-windows-msvc
rustup component add rustfmt clippy
```

Optional: Python (`winget install Python.Python.3.12`) for plugins
and repo scripts, Node.js and Ruby for native shebangs, Tor Browser
or a standalone `tor` for Tor transport, Android SDK Platform Tools
(`adb`/`fastboot`) for the Android tooling. Heimdall, usb_modeswitch
and PuTTY have their own Windows installers; PuTTY's `plink` works
with `serial plink`.

## Optional tools per program

| Program | Optional | What for |
|---|---|---|
| ZLOM | `tor` / Orbot | `tor` builtin, SOCKS5 transport for child commands |
| ZLOM | `python3` | Python plugins (Plugin API 2.0) |
| ZLOM | `bubblewrap` (`bwrap`) | `full` sandbox, plugin isolation |
| ZLOM | `man` | man pages (the `man` builtin works without it too) |
| ZLOM / COLA | `adb`, `fastboot` (android-tools) | devices, APK installs, flashing your own device |
| ZLOM / COLA | `heimdall` | Samsung flashing (download mode, PIT) |
| ZLOM / COLA | `usb_modeswitch`, `lsusb` (usbutils) | USB modem switching, USB listing |
| ZLOM / COLA | `plink`/`putty`, `picocom`/`minicom`/`screen` | SSH and serial terminal |
| COLA | `e2fsprogs` (mke2fs/debugfs) | ext4 images only: `cola img --fs ext4`, `rdza install` of an ext4 image; FAT/ISO native |
| COLA | `cargo-apk` + Android SDK/NDK | `cola apk build/check` (APK in Rust); `cola apk install/run` adds `adb` |
| COLA | `make`, `cmake` (+ `ninja`), `npm`/`node`, `gradle`, `python3` | build backends for other people's projects |
| RDZA | `bzip2`, `xz`, `zstd`, `lz4` | `.tar.bz2/.xz/.zst/.lz4` archives and single files |
| RDZA | `7z`/`bsdtar`, `unrar`/`bsdtar` | `.7z`, `.rar` archives |
| RDZA | `rpm2cpio` + `cpio` | `.rpm` installs |
| RDZA | `flatpak`, `snap` | `.flatpak`, `.snap` installs |
| RDZA | `openssl` (CLI) | Ed25519 module and release signing |
| RDZA | `tor` | Tor transport for repositories (`.onion` always via Tor) |
| Translations | `python3`, `node`, `ruby`, `cc`, `c++` | `--run` for py/node/ruby/c/cpp targets; Rust and MOULD targets need `rustc`/`mouldc`; Kotlin `--run` reports a clear error (no runtime) |
| MOULD | `rustc` | `mouldc build/run` compiles through Rust |
| SWAPSRV | `rustc` | validating/compiling MOULD modules before publishing |
| CX80 | `rustc`, `zlom-ai` in PATH | execution via compilation to Rust; the `--require-ai` guard needs zlom-ai |
| ZLOM-AI | `cargo`/`cola`, `clamscan`, `auditctl`, Wazuh, OpenDKIM | module tests and security audit; a missing tool = SKIP, not failure; ollama optional, loopback only |
| ZLOM-EDIT/PROC/DB/DEV/USB | `git` (dev), system tools per feature | a missing tool = clear feature error, the program still runs |
| ZLOM-CLOVER | none | offline demo game, virtual credits |
| repo (dev) | `gh`, `glab` | creating GitHub/GitLab releases |
| repo (dev) | `python3` | `scripts/gen-man.py`, `scripts/termux-to-rdza-index.py` |

## Quick start

Termux:

```sh
pkg install git rust clang make pkg-config unzip python
git clone <repo> ZLOM-Rust-shell
cd ZLOM-Rust-shell
cola test --offline   # after the first COLA build; before that: cargo test in each project
```

Debian:

```sh
sudo apt install build-essential git curl pkg-config
# rustup as above, then:
git clone <repo> ZLOM-Rust-shell
cd ZLOM-Rust-shell/Programs/zlom && cargo build --release
```
