# Changelog

## Unreleased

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
