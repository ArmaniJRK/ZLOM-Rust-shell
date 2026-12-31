# Changelog

## Unreleased

- Disk images: `cola img build|verify|info` (FAT16/FAT32
  natively in Rust, ext4 via mke2fs, MBR, bootable/bootloader),
  `cola iso build|verify|info` (ISO9660+Joliet, El Torito
  BIOS/UEFI, isolinux/EFI autodetection), .sha256 checksums,
  `rdza install ./file.img|./file.iso` (FAT/ISO natively,
  ext4 via debugfs). Docs: docs/cola-images.en.md.

- Android tools in ZLOM and COLA: `android`/`flash`/`serial`
  builtins and `cola android|flash|serial|usb` (adb/fastboot,
  heimdall, usb_modeswitch, putty/plink, picocom), device
  detection, own-device flashing with `--confirm <serial>`,
  `--dry-run` with image SHA-256, partition allowlist,
  unlock/FRP/erase rejected; `cola apk install|run` via adb.
  RDZA packages: repo/android-tools-index.json and source
  descriptors Programs/rdza/packages/{heimdall,usb-modeswitch,putty}.
  Docs: docs/android-tools.en.md.

- COLA without cargo: cargo-like tests (all bins, integration,
  doctests, examples, selectors, CARGO_BIN_EXE_*), src/bin
  autodiscovery, features and optional deps, native Cargo.toml
  reading, toolchain from rust-toolchain.toml, rustc version in
  the fingerprint, registry cache, parallel bins (COLA_JOBS).

- Ed25519 repository index signing: `rdza repo keygen` (pair in
  `~/.rdza/keys`, private 0600, refuses to write inside a git tree),
  `rdza repo sign|verify` (`signature` field, repository/expiry
  binding, v2 payload shared with update-time verification for
  `--signed` repositories; docs/repositories.en.md).

- COLA crates.io registry: semver resolver with backtracking and feature unification, .crate download with SHA-256 verification, registry proc-macros, cargo-compatible build scripts (env and directives), bench, integration tests, fmt --check, clippy with dependencies. .rdza manifest, no Cargo.toml.

- COLA native: SWAPSRV dependencies with semver requirements
  (`swapsrv:name@^1.2`, `~`, ranges, `1.x`, `latest`; bare x.y.z
  still exact), resolved from `GET /module/<name>`, `--offline`
  from cache; basic workspaces (`workspace { members }`, dependency
  order, `-p`/`--workspace`/`--exclude`, `workspace:name@req`);
  `cola doctor` (toolchain/targets/manifest/SWAPSRV); `cola doc`
  with deps, crate version, index and `--document-private-items`/
  `--open`/`--no-deps`. `rdza release sign|verify|check`: release
  signing (Ed25519 PEM / HMAC, metadata payload) and
  stable/beta/nightly update channels (docs/release.en.md).

- Repository set: main (1000, signed), local swapsrv
  127.0.0.1:7421 (900), testing (700, disabled), mirror (100,
  fallback). Official addresses are *.example.invalid placeholders,
  skipped when fetching. rdza repo list|add|remove|enable|disable,
  per-repository Tor/HTTPS transport and required signature
  (docs/repositories.en.md).

- Security audit (docs/audit.en.md): maintainer-script/build sandbox
  with user choice --sandbox=full|limits|off (+ config
  sandbox { mode = ... }, RDZA_SANDBOX; default limits). full =
  bubblewrap namespaces/seccomp, clear error when unavailable, never
  a silent downgrade (Termux/Android/macOS/Windows: full
  unavailable). limits = env allowlist, process-group timeout,
  rlimits. off = explicitly none. RDZA_YES=1 no longer authorizes
  maintainer scripts (separate consent: prompt /
  RDZA_ALLOW_SCRIPTS=1).
- Audit fixes: registry package-name traversal (provides), bundle,
  manifest conffiles/bin, .deb member traversal; cached index follows
  signature policy, signature failure is not masked; redirects cannot
  downgrade HTTPS->HTTP/onion->clearnet; own safe tar and ZIP
  extractors (links/devices rejected, setuid stripped, size/count
  limits), 7z/rar via bsdtar or preflight; git URL validation and
  --no-recurse-submodules; prefetch verifies SHA before caching;
  state files 0600/0700 atomic without following symlinks; parser
  depth/size limits (no more stack overflow on crafted manifests);
  strict OpenSSH Ed25519 key parsing, verify_strict, index signature
  v2 with repository/expiry binding.

- Meth module (narrow): rdza meth analyze, ELF/PE/APK metadata,
  sections with entropy, strings, imports. No payload signatures.


- Autopsy module: rdza autopsy analyze/timeline/hash, file and
  package analysis (magic bytes, SHA-256, entropy, strings,
  ELF/PE, tar/zip/deb, duplicates, timeline). Removed partial
  meth edits that broke the build (missing meth.rs module).


- COLA in place of cargo and make: cargo commands delegated to
  real cargo (identical arguments and exit code, publish requires
  --yes), make commands (default target, targets, -j, -C, -f,
  VAR=value), APK in Rust cola apk build|check|install|run and
  cola build --apk, alias/scripts/cargo wrapper
  (cola --install-alias), docs/cola.md.

- COLA is invoked as the separate `cola <action>` program; there
  is no cola/chimera/maltego subcommand in rdza. COLA logic lives in
  the src/lib.rs library; the cola binary does not shell out to rdza.

- RDZA 0.7.0: the build backend is named COLA (one backend, works
  like the former OdRdza; legacy OdRdza.rdza read only for
  configuration compatibility), cola program (Rust binary + wrapper),
  Cola.rdza descriptor, cola apk via cargo-apk, Chimera CI module,
  Maltego export module, auto-translation before build.


- Build backends: BuildBackend trait and registry in src/backend.rs
  (cola, cargo, cmake, make, script, npm, gradle, python), new
  script backend (build.sh/test.sh/install.sh/clean.sh), commands
  rdza backend list|new <name>|detect|run <build|test|install|clean>,
  template src/backend_template.rs, example
  examples/backend-przyklad, docs/backend.md PL+EN.

- RDZA 0.6.0: Tor/HTTPS transport completed — tor = true|false|auto
  in config (transport { tor = auto socks5 = "127.0.0.1:9050"
  tor_required = false }), RDZA_TOR=1|0|auto, RDZA_TOR_REQUIRED,
  global --tor/--no-tor/--tor=auto flags, .onion always via Tor
  (http only for .onion, repo add accepts onion), tor_required
  fail-closed with no clearnet, clear error when Tor is not
  running. Auto-translation: extensionless entrypoint shebang and
  foreign entrypoint with language=rust also translate to Rust.

- RDZA 0.5.0 (polish, src/polish.rs module): snapshot create/list/
  restore/delete (installed-set generations, diff, -y/confirm,
  journal), why (required-by chain), size, offline bundle
  export/import (cached archives + index slice + manifest.rdza with
  SHA-256, verified before install), key add <file.pub>/list/remove
  (keyring ~/.rdza/keyring.rdza, full/marginal trust, SHA-256
  fingerprint, used by index verification), audit --network (static
  service/daemon/port audit, own system) and audit --licenses,
  graph [--dot], gc [--dry-run] (hash dedup), apply <profile.rdza>
  (install/remove/hold, idempotent), verify, transaction log
  ~/.rdza/audit.log (0600, allowlist, no secrets) behind rdza
  history, maintainer scripts: environment whitelist + package cwd
  + 30 s timeout. Manifest: optional package.license. Not
  integrated: P2P LAN, delta updates, reproducible builds,
  IoT code directly, getit (reasons in README).

- RDZA 0.4.0: apt/pkg-style package handling (separate update/upgrade,
  purge, autoremove, depends/rdepends, policy, hold/unhold, pin,
  list --upgradable, clean/autoclean, source, build-dep, sbom,
  completions, moo), resolver with conflicts/provides/recommends/
  suggests, status.rdza database, maintainer scripts with consent,
  conffiles, repository priorities, offline cache, parallel prefetch.
  Archive installs: .deb, .rpm, .apk, .tar, .tar.gz/.bz2/.xz/.zst/.lz4,
  .zip, .7z, .rar, .gz/.bz2/.xz/.zst/.lz4, .AppImage, .flatpak/.snap via
  system tools; rdza pack creates .tar.gz and .deb.

- Copy in ZLOM repo Programs/rdza; automatic translation of foreign-language packages to Rust via Translations (RDZA_NO_AUTOTRANSLATE=1 disables), rdza translate.

This document describes the features and development phases of RDZA, RDZA,
OdRdza and the included ZŁOM prototype. It does not rewrite or reconstruct Git
commit history.

---

## Unreleased

### RDZA — CLI and package management

- Continued development of the Rust CLI program named `rdza`
within the RDZA ecosystem.
- Package commands:
`install`, `remove/uninstall`, `update/upgrade`, `search`, `info/show`,
`list/ls`, `refresh`, `plan`, `repo`, `key`, `profile`, `doctor`, `lock`,
`sync`, `history`, `download`, `outdated`, `check`, `freeze`, `cache`, `run`
and `registry`.
- `rdza.rdza` manifests in RDZA's own format describe package kind,
language, target, entry point, dependencies and host requirements.
- Configuration, profiles, audit modules, the lockfile and the OdRdza
descriptor also use the own format; the `toml` crate dependency is
removed. Legacy `.toml` files produce a clear rewrite hint.
- Multiple HTTPS registries, semver versioning, recursive dependency
resolution and the `rdza.lock` lockfile.
- Installation plans with preflight checks and rollback of newly
installed packages when a transaction fails.
- Reverse-dependency protection, transaction history, package profiles
and cache management.
- Aptitude-style TUI with search, filtering, refresh, installation
and confirmed removal.

### Integrity, cryptography and security

- SHA-256 archive verification before extraction and archive-path
validation.
- Optional Ed25519 registry-index signatures and trusted-key management.
- Age-format passphrase-based file encryption.
Existing files are not overwritten; new Unix files receive mode `0600`.
- Optional Tor SOCKS5 transport for RDZA HTTP(S) index and archive
requests.
- Tool and module auditing with text or JSON reports.
Configured checks run only when explicitly requested.

### OdRdza and build workflows

- OdRdza project-lifecycle backend configured through
`OdRdza.rdza`.
- Available actions:
`deps`, `configure`, `build`, `test`, `check`, `install`, `package`, `clean`
and `rebuild`.
- Shared build-backend selection: Cargo, CMake, Make, npm, Python,
Gradle/Kotlin and OdRdza.
- Tool checks through PATH and native-library checks through
pkg-config. Recipe steps launch programs directly, without a shell.

### Translation and interoperability

- Registry of 30 directional routes across C, Node.js, Python, Rust,
Kotlin and Ruby.
- Commands: `rdza translate routes` and `rdza translate plan`.
- Module naming convention: `<source>2<target>`.
- Experimental Python-to-Rust adapter for a restricted syntax subset,
including typed functions and selected if/else constructs.
- Documentation for the intermediate representation, semantic
preservation and library interoperability.

**Implementation status:** 30 registry entries do not mean 30 completed
translators. Python-to-Rust is experimental. The other routes are registered
but not implemented.

### Android

- Defined the Rust-first direction: Android ABIs, Android NDK,
JNI/NativeActivity, and APK packaging and signing with Android SDK tools.

**Status:** this is a target architecture, not a claim that a universal APK
pipeline is complete.

### ZŁOM — independent shell

- Added the independent Rust system-shell prototype ZŁOM.
- Initial components include a command parser and the
`sender`, `receiver`, `protocol` and `security` modules.

**Status:** this is a prototype, not a complete system shell. The shared
`/swap` channel remains a separate future component that requires an agreed
protocol specification first.

---

### External integrations and tools

- Restored a dedicated inventory of integrations and tool statuses.
- Documented Cargo, CMake, Make, npm, Python, Gradle/Kotlin
and OdRdza build backends, plus pkg-config library checks.
- Distinguished Chimera Linux and Nikto probes, the local Maltego
adapter, and the Metasploit metadata catalogue.
- Marked Autopsy, The Sleuth Kit, bulk_extractor, hashdeep
and binwalk as unconfirmed / planned adapters.
- Added the Rust dependency overview and instructions for registering
additional tools through rdza-modules.rdza.

Details: [Integrations and tools](docs/integrations-and-tools.en.md).

## v0.1.2 — prerelease

- Preserved distribution materials and artifacts labelled `v0.1.2`.
- The repository contains an Android aarch64 binary/archive and
SHA-256 checksum files.
- Release scope is described in the
[release notes](releases/v0.1.2/RELEASE_NOTES_v0.1.2.md).

---

## Earlier development

- Extracted the Rust package manager into its own repository.
- Added the build module and shared build interface.
- Added Polish and English documentation and Rust CI checks.
- Gradually clarified project naming and separated RDZA, RDZA
and OdRdza responsibilities.

---

## Status terminology

- **Implemented** — code for the feature exists in the current branch.
- **Experimental** — works within a limited scope; full compatibility
or production readiness must not be assumed.
- **Registered / planned** — an inventory entry, description or
architectural direction exists, but implementation is incomplete.
- **Target** — intended architecture, not a current functional guarantee.

---

Commit history remains intact. This changelog explains it in terms of features
and project phases.

## Unreleased
- COLA native builder: .rdza manifest, rustc without cargo/TOML, path/SWAPSRV deps, cache, cola.lock.rdza, --compat-cargo legacy.
- Module Registry: rdza module search|install|update|publish|sign|verify|list|info (SWAPSRV, .rlib/.so/.a/.o/bin/.rdza artifacts, HMAC/Ed25519) and Universal FFI (.rdza descriptors, .so calls, Rust/Python wrappers).
