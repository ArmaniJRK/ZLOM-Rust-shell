# RDZA — package, application and tool manager

[Polski](README.md) [Changelog](CHANGELOG.en.md) [Historia zmian](CHANGELOG)
[Integrations and tools](docs/integrations-and-tools.en.md) [Integracje
PL](docs/integrations-and-tools.md) zmian](CHANGELOG) · [Integrations and
tools](docs/integrations-and-tools.en.md) · [Integracje
PL](docs/integrations-and-tools.md)

RDZA is an ecosystem for managing packages, applications, dependencies and
build workflows. Its current user-facing program is written in Rust and
exposes a CLI named **RDZA** (command: `rdza`). The names describe different
project layers. This project is under active development; implemented,
experimental and target features are distinguished below.

## Names and responsibilities

- **RDZA** — the package-management ecosystem: metadata, indexes,
versions, dependencies, installation, cache and synchronization.
- **RDZA** — the current CLI program and orchestration layer.
The current executable is named `rdza`.
- **COLA** — a configurable backend for building, testing and packaging
projects. It is not the package manager or a language translator.
- **ZŁOM** — an independent Rust system-shell project. Its current
prototype lives under `zlom/` and is independent of RDZA/COLA.

The repository is named RDZA-manager, while Cargo currently defines the
package and binary as rdza, version 0.5.0, Rust Edition 2021 and minimum Rust
1.85. Repository, ecosystem and executable names refer to different layers.

## Quick start

Requires Rust/Cargo compatible with rust-version in Cargo.toml.

    cargo test
    cargo build --release
    ./target/release/rdza --help

## RDZA package-management features

The program handles local packages, Git sources, a remote index, semver
versions and dependencies. The rdza.rdza manifest (RDZA's own format) describes package name,
version, kind, language, target, application entry point, dependencies and
host requirements.

    rdza install <PACKAGE[@VERSION]|PATH|GIT_URL>
    rdza remove <PACKAGE>          # alias: uninstall
    rdza update [PACKAGE]           # alias: upgrade
    rdza search <TEXT>
    rdza info <PACKAGE>             # alias: show
    rdza list                       # alias: ls
    rdza refresh
    rdza plan <PACKAGE[@VERSION]>
    rdza repo list|add|remove|enable|disable  # set: main/swapsrv/testing/mirror, docs/repositories.en.md
    rdza repo keygen|sign|verify  # Ed25519 index signing, key in ~/.rdza/keys
    rdza key list|add|remove
    rdza profile list|show|install <FILE>
    rdza doctor
    rdza lock
    rdza sync
    rdza history
    rdza download <PACKAGE[@VERSION]>
    rdza outdated
    rdza check
    rdza freeze
    rdza cache list
    rdza cache clean
    rdza run <APP> [ARGS...]
    rdza registry

Command details:
- download fetches an archive into the cache and verifies SHA-256; it does not
install it.
- plan preflights requirements and displays the dependency plan before
installation.
- lock writes resolved versions to rdza.lock; sync restores versions from the
lockfile.
- check verifies installed dependency compatibility; freeze prints a package
snapshot.
- remove protects packages required by other installed packages.
- Profile installation is preflighted and transactional; newly installed
packages are rolled back if the transaction fails.
- doctor diagnoses the environment and installed-package consistency.

### Registries, integrity and installation

- Multiple named HTTPS registries.
- Index entries with semver versions, archive URLs and SHA-256 digests.
- Archive SHA-256 verification before extraction and archive-path validation.
- Ed25519 index signatures: `rdza repo keygen|sign|verify` (private key
  in `~/.rdza/keys`, never in a repo), verification on update for `--signed`
  repositories, and trusted-key management (docs/repositories.en.md).
- Signature enforcement through require_signatures = true in
~/.rdza/config.rdza.
- Dependency-cycle detection, reverse-dependency protection and transactional
rollback.
- Host requirements can declare tools, runtimes and libraries. Executables are
checked on PATH and libraries through pkg-config; RDZA does not automatically
install host system libraries.

An index signature and an archive digest are different mechanisms. The current
implementation verifies index signatures, not publisher signatures on every
archive. Without signature enforcement, an unsigned index may be accepted with
a warning.

### Script/build sandbox

Maintainer scripts and builds (RDZA backends, COLA steps, cola
cargo/make delegation, APK tools, auto-translate, audit modules) run
in a user-chosen sandbox: `--sandbox=full|limits|off` (flag >
`RDZA_SANDBOX` > config `sandbox { mode = "limits" }` > default
`limits`).

- `full`: Linux + bubblewrap — namespaces, read-only root, writable
  only the project/package dir and `/tmp`, no network, seccomp,
  clean environment. When unavailable (no bwrap, Termux/Android,
  macOS/Windows) the command is not run and a clear error is
  returned — never a silent downgrade.
- `limits` (default): environment allowlist (secrets dropped),
  timeout killing the process group, CPU/file rlimits. No filesystem
  or network isolation.
- `off`: explicitly no sandbox, full environment.

Maintainer-script consent is separate from install confirmation
(prompt or `RDZA_ALLOW_SCRIPTS=1`); `RDZA_YES=1` does not replace it.
Full security audit: docs/audit.en.md.

### Windows

`cargo check --target x86_64-pc-windows-gnu --all-targets` passes with
no warnings. Degradation is explicit, never silent: the `full`
sandbox is unavailable (clear error, the command does not start),
`limits` provides the environment allowlist and a timeout that kills
the process (no rlimits or process groups — those are Unix
mechanisms), 0600/0755 file modes are not applied (Windows ACLs), the
home directory comes from `USERPROFILE`, and Android tools
(`cola apk`/`flash`) are also looked up as `adb.exe`/`fastboot.exe`
in `PATH`, `%USERPROFILE%\.rdza\bin` and `COLA_TOOLS_DIR`.

### Terminal UI and profiles

rdza tui (alias rdza ui) opens an aptitude-style interactive manager: browse
registry and local packages, filter, refresh, install and remove after
confirmation.

Keys: ↑/↓ or j/k — select; / — search; Tab — all/installed; i — install; d —
remove; R — refresh; q — quit.

.rdza profiles define reusable package sets installed together.

## Build backends and COLA

The shared rdza build command detects a backend or lets the user select one
with --system. Integrated build paths include Cargo, CMake, Make, npm, Python,
Gradle/Kotlin and COLA. Availability depends on host tools and project
configuration.

COLA is a configurable project-lifecycle backend described by Cola.rdza.
Its actions are:

    cola deps
    cola configure
    cola build
    cola test
    cola check
    cola install
    cola package
    cola clean
    cola rebuild

COLA also stands in for cargo and make. Cargo commands (build
--release, check, test, run, add, remove, update, search, publish
--yes, init, new, fmt, clippy, doc, bench, tree, metadata,
login/logout, help <COMMAND>) delegate to real cargo with identical
arguments and exit code. Make commands: bare cola is the default
target, cola <TARGET>, -j N, -C DIR, -f FILE, VAR=value. APK in
Rust: cola apk build|check|install|run or cola build --apk.
Priority: cargo flags to cargo; without flags Cola.rdza before
Cargo.toml, Cargo.toml before Makefile. In place of cargo: alias
cargo=cola or the scripts/cargo wrapper (cola --install-alias).
COLA delegates to cargo/make; it does not reimplement their
internals. Details: docs/cola.md.

The descriptor declares tools/libraries and step programs, arguments, working
directories and environment. Programs are launched directly, without a shell;
the working directory must remain inside the project. COLA does not install
host system packages. Cola.rdza is an executable recipe whose steps run in the sandbox (limits by default, see above), but still code — run
trusted descriptors only.

Your own backend: `rdza backend list|detect|run <build|test|install|clean>`,
`rdza backend new <name>` scaffolds a new backend (COLA descriptor,
Rust module stub, README, scripts). The `script` backend builds a
project from `build.sh`/`test.sh`/`install.sh`/`clean.sh`. Module
template: `src/backend_template.rs`, example:
`examples/backend-przyklad/`, docs: `docs/backend.en.md`.

## Language translation and interoperability

The language family contains C, Node.js, Python, Rust, Kotlin and Ruby. The
registry describes 30 independent directional routes, each named
<source>2<target>.

    rdza translate routes
    rdza translate plan python rust
    rdza translate python2rust input.py [output.rs]

**30 entries do not mean 30 finished translators.** The only currently
executable route is an experimental, limited Python-to-Rust adapter: typed
functions, int/bool parameters and return types, a single return, literals,
names, parentheses, unary minus, integer arithmetic and a restricted if/else
form. Unsupported syntax is rejected. Python integers are arbitrary precision;
mapping them to Rust i64 does not preserve that property.

The other routes are registered but not implemented. Production status
requires a parser, semantic mapping, emitter/binding, diagnostics, conformance
tests, dependency/license handling and CI. See docs/language-interop.md,
translations/README.md and docs/first-adapter.md.

**Rust-first rule:** Rust is the primary implementation language for the core
and the default migration target. Other languages provide interoperability,
library reuse and migration paths. Prefer FFI/ABI, official bindings,
WebAssembly or RPC before rewriting libraries.

## Android and APK builds

The target direction is Rust application logic, compilation for selected
Android ABIs with the Android NDK, JNI/NativeActivity integration, then
manifest/resource assembly, packaging, alignment, signing and APK verification
with Android SDK tools. Kotlin/Java may act as a thin bridge to platform APIs.

This is a target architecture, not a claim that a complete automated APK
pipeline exists. Full support requires the backend, ABI and device/emulator
tests, signature verification and CI.

## File encryption

rdza crypto encrypt FILE and rdza crypto decrypt FILE.age use the age format
and passphrase-based encryption (scrypt). Passphrases are entered without
echo, a minimum of 12 bytes is required, input files are never overwritten,
and new Unix files receive mode 0600. This is not a custom cryptographic
algorithm or package-signing mechanism.

    rdza crypto encrypt backup.tar
    rdza crypto decrypt backup.tar.age
    rdza crypto encrypt config.rdza --output config.rdza.age

## Tool and module audit

    rdza audit
    rdza audit --json
    rdza audit --strict
    rdza audit --run

The audit checks tool availability and versions, can emit JSON and — only with
explicit --run — executes configured checks. Extra modules are described in
rdza-modules.rdza, based on rdza-modules.example.rdza. Configured programs run
with the user's permissions, so use trusted entries only. Nikto scanning
requires an explicit authorized target through RDZA_NIKTO_TARGET.

## Tor/HTTPS transport

RDZA downloads indexes and archives over HTTPS (rustls), optionally
through a local Tor SOCKS5 proxy with proxy-side DNS (socks5h).

    rdza transport-tor on
    rdza transport-tor auto
    rdza transport-tor on 127.0.0.1:9050
    rdza transport-tor status
    rdza transport-tor test
    rdza transport-tor off
    rdza --tor update        # one-off through Tor
    rdza --no-tor install x  # one-off direct HTTPS

Modes: `tor = false` HTTPS only, `tor = true` always Tor,
`tor = auto` Tor when the SOCKS proxy answers, HTTPS otherwise.
Config in ~/.rdza/config.rdza:

    transport {
        tor = auto
        socks5 = "127.0.0.1:9050"
        tor_required = false
    }

Overrides: RDZA_TOR=1|0|auto, RDZA_TOR_PROXY, RDZA_TOR_REQUIRED=1
and --tor/--no-tor/--tor=auto flags before the command. .onion
addresses always go through Tor (http allowed only for .onion,
e.g. `rdza repo add onion http://<address>.onion/index.json`);
plain http is refused. `tor_required = true` is fail-closed:
without a running Tor downloads error out, never clearnet. When
Tor is not running the error says how to start it (Termux:
pkg install tor, then tor; or Orbot, SOCKS usually
127.0.0.1:9150). TLS stays on. The transport does not tunnel
external Git processes.

## ZŁOM — independent shell prototype

ZŁOM lives under zlom/ and is developed as a separate Rust shell. The current
code is an early prototype containing a command parser and
sender/receiver/protocol/security components. It is not yet a complete system
shell or a finished secure IPC channel.

ZŁOM is not a RDZA or COLA submodule. A shared data and command channel
(working name /swap) remains a separate future component; its protocol and
security boundaries must be specified before implementation.

## Repository layout

- src/ — RDZA program source.
- translations/ — route registry and interoperability documentation.
- registry/ — package index.
- docs/ — technical documentation.
- zlom/ — independent ZŁOM shell prototype.
- dist/ and releases/ — artifacts and release materials.
- .github/workflows/ and .gitlab-ci.yml — CI automation.

## Security and limitations

The project includes archive SHA-256 verification, path validation, rejection
of symbolic/hard links in the supported extraction flow, optional Ed25519
index signatures, reverse-dependency checks, installation rollback and age
file encryption. This does not mean all inputs and scripts are sandboxed.

Limitations: no publisher signature for every archive; direct Git installs do
not yet provide full commit pinning and signature verification; COLA recipes
and audit configurations launch programs with the user's permissions; Tor
covers RDZA HTTP(S) requests, not external Git. Never store keys, passphrases
or secrets in the repository.

## Documentation

- docs/cola.md — COLA backend.
- docs/backend.en.md — writing your own build backend, template and example.
- docs/rdza-build.md — shared build interface.
- docs/rdza-crypto.md — file encryption.
- docs/rdza-audit.md — tool audit.
- docs/language-interop.md — translation architecture.
- docs/first-adapter.md — Python-to-Rust adapter.
- CHANGELOG.en.md and CHANGELOG — project history.

## License

MIT — see LICENSE.

## External program integrations

See the integration inventory for build backends, libraries, Chimera Linux,
Maltego, Nikto, Metasploit and forensic tools, with implementation statuses:
[docs/integrations-and-tools.en.md](docs/integrations-and-tools.en.md).


## Automatic translations (ZLOM)

This copy of RDZA lives in the ZLOM repo under `Programs/rdza/`
and depends on the `Translations/` library from that repo. An
application package with `package.language`
python/node/kotlin/c/cpp/ruby (or a foreign-extension entrypoint)
is automatically translated to Rust on `rdza install`, compiled
with rustc into `target/release/`, and `rdza run` runs the binary.
`RDZA_NO_AUTOTRANSLATE=1` restores the interpreter path.
`rdza translate [--from LANG] [--to LANG] [FILE] [-o OUTPUT]`
translates any file.

## apt/pkg-style package handling (0.4.0)

    rdza update                     # refresh lists, cached in ~/.rdza/lists
    rdza upgrade [PACKAGE]          # respects hold and pin
    rdza install [-y] [-s] [--no-recommends] [--reinstall] [--allow-downgrade] PACKAGE...
    rdza remove|purge|autoremove
    rdza search|show|list [--upgradable]|depends|rdepends|policy|source
    rdza hold|unhold|pin PACKAGE [REQ]
    rdza download|clean|autoclean|check|build-dep|sbom|completions|moo

Resolver: semver dependencies, conflicts, provides (virtual packages),
recommends installed by default, suggests printed, `-s` simulation,
`-y` assume yes, downgrade guard. Status database `~/.rdza/status.rdza`
(dpkg-style): manual/auto, hold, pin, files, conffiles, checksum.
Transactions with lock, journal and rollback. Maintainer scripts from
the manifest only with consent, 30 s timeout. Conffiles preserved on
upgrade unless `RDZA_FORCE_CONFNEW=1`. Multiple registries with
priorities (`priorities { name = 500 }` in config), Ed25519 signed
index, offline list/archive cache, parallel plan prefetch. `rdza sbom`
prints CycloneDX JSON, `rdza completions zlom|bash` prints completions.

Manifest relations block: `conflicts`, `provides`, `recommends`,
`suggests`, plus `scripts { post_install = "..." }` and
`conffiles { files = [...] }`. Registry index JSON may carry the same
fields plus `depends` and `source`.

## Installing from archives

    rdza install ./package.deb
    rdza install ./program-1.2.3.tar.gz
    rdza install -s ./file.zip
    rdza install --prefix ~/opt ./file.tar.xz
    rdza pack . --format deb

Supported (extension + magic detection): .deb (pure Rust ar/control/
data, maintainer scripts with consent), .tar, .tar.gz/.tgz (pure Rust),
.tar.bz2/.tar.xz/.tar.zst/.tar.lz4 (GNU tar), .zip/.jar (unzip/bsdtar),
.7z (7z/bsdtar), .rar (unrar/bsdtar), single .gz/.bz2/.xz/.zst/.lz4,
Alpine .apk (.PKGINFO), Android .apk (stored as app archive, not
installed into Android), .rpm (rpm2cpio+cpio when present), .AppImage
(copied +x), .flatpak/.snap (only via flatpak/snapd when installed).
Missing tools produce a clear error naming the tool. Path traversal and
escaping symlink protection, archive SHA-256 in status, tracked files,
`rdza remove` uninstalls. Name/version from metadata or file name.

## Expansion and modules from other programs

Already compiled in: Translations, .rdza format, i18n, TUI. Candidates:
ArmaniOS getit (concept only, no Rust code). A shared Programs/common
crate is deferred: format/i18n/tui exist as copies in zlom and rdza.
Further ideas: delta updates, per-package signatures, mirror fallback,
aarch64 cross-arch via manifest target, reproducible builds, SBOM-based
vulnerability audit.

## Polish 0.5.0: snapshots, offline bundles, keyring, audits

    rdza snapshot create [NAME]     # installed-set generation in ~/.rdza/snapshots/
    rdza snapshot list|restore <NAME> [-y]|delete <NAME>
    rdza why <PACKAGE>              # manual or required-by chain
    rdza size [PACKAGE]             # tracked-file sizes, largest first
    rdza bundle export <FILE.tar.gz> [PACKAGES...]  # offline sneakernet
    rdza bundle import <FILE> [-y]  # verifies SHA-256, installs offline
    rdza key add <FILE.pub> [--trust full|marginal] [--id ID]
    rdza key list|remove <ID>       # keyring ~/.rdza/keyring.rdza, SHA-256 fingerprint
    rdza audit --network            # services/daemons/ports in packages (static)
    rdza audit --licenses           # license summary
    rdza graph [PACKAGE] [--dot]    # dependency graph text/DOT
    rdza gc [--dry-run] [-y]        # cache: drop non-status/index + duplicates
    rdza apply <PROFILE.rdza> [-y]  # declarative install/remove/hold, idempotent
    rdza verify [PACKAGE]           # tracked files exist, checksums where recorded
    rdza history                    # transaction log ~/.rdza/audit.log (0600)

A snapshot is a `status.rdza` copy plus `snapshot.rdza` metadata;
restore shows the diff (+ install, ~ version change, - remove),
requires `-y` or confirmation, takes missing packages from
cache/index (preflight: if something is unavailable, nothing
changes), and leaves a journal.rdza entry during the operation. A
bundle holds cached archives, an index slice (`index.json`) and a
`manifest.rdza` with the SHA-256 of every archive; import verifies
all checksums first, then installs without network. Public key
files: raw/base64/hex or an OpenSSH `ssh-ed25519 AAAA...` line; the
keyring is used for index signature verification (marginal =
accepted with a warning), legacy `trusted_keys` in config.rdza keep
working, as does the old `rdza key add <ID> <BASE64>` form. Apply
profile:

    packages {
        install = ["app", "core@=1.2.0"]
        remove = ["old"]
        hold = ["app"]
    }

The transaction log records every mutating command with a timestamp
but only the command name and package identifiers (allowlist like
an audit allowlist: no contents, credential URLs, keys or
secrets). Maintainer scripts: consent as before (consent
model: nothing runs without explicit
consent), 30 s timeout, cwd restricted to the package directory,
whitelisted environment only (PATH, HOME, LANG, LC_ALL, TERM,
TMPDIR, PREFIX + RDZA_*), no inherited secrets; there is no hard
memory cap (Termux/Android often rejects RLIMIT_AS), the bound is
timeout plus consent.

Integrated concepts: consent model (nothing without explicit
consent), audit allowlist, RDZA-manager
zlom/{protocol,security} (Ed25519 keyring, checksum bundles),
iot_defense/iot_catalog (static own-system exposure audit, no
probing of other hosts), ZLOM (0600 audit log, sandbox). Candidates
NOT integrated, with reasons: P2P LAN sharing (needs a
discovery/consent protocol design), delta updates (needs server
support), reproducible builds (needs build-environment pinning),
IoT catalog code directly (Python, wrong domain), ArmaniOS getit
(concept only, no Rust code).

## COLA — one backend, standalone program

The build backend is named COLA (works like the former OdRdza, but it
is one backend named cola; the legacy `OdRdza.rdza` descriptor is read
only for configuration compatibility). Descriptor: `Cola.rdza`.

    cola build|test|install|clean|deps|configure|check|package|rebuild [--dir DIR]
    cola build
    cola apk build|check|install   # APK via cargo-apk, see examples/cola-apk
    cola chimera                   # Chimera CI pipeline from the chimera block
    cola maltego export [-o FILE]  # Maltego entities/transforms of the package graph

The `cola` program: Rust binary `src/bin/cola.rs` or the `scripts/cola`
wrapper. Foreign entrypoints auto-translate to Rust before building.
Rust core, Tor/HTTPS transport as in RDZA.

## Autopsy

File/package analysis: `rdza autopsy analyze <file|dir> [--json]`,
`rdza autopsy timeline <dir>`, `rdza autopsy hash <file>`. Magic-byte
type, SHA-256, entropy, strings, ELF/PE headers, tar/zip/deb
listing, hash duplicates. Details: [docs/autopsy.md](docs/autopsy.md).

## Meth

ELF/PE/APK metadata analysis: `rdza meth analyze <file> [--json]`,
sections with entropy, strings, imports. Details:
[docs/meth.md](docs/meth.md).

## Module Registry and Universal FFI

`rdza module search|install|update|publish|sign|verify|list|info` —
libraries and artifacts (.rlib/.so/.a/.o/binary/.rdza) via SWAPSRV,
HMAC/Ed25519 signatures. `rdza ffi info|call|gen` — call .so from a
.rdza descriptor. Details: [docs/module-registry.en.md](docs/module-registry.en.md).
