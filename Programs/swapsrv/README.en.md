# SWAPSRV — module/library server

SWAPSRV shares modules and libraries from a directory over a TCP
port so another program can fetch them or send its own. Rust core,
zero dependencies beyond this repo's own Translations crate.
Service descriptor: `Programs/SWAPSRV.arm21`.

The server is **bidirectional**: another program publishes its module
(`swapsrv put`), the server verifies SHA-256 and signature, never
overwrites silently, and writes an audit log. Localhost bind by
default; publishing requires a token and explicit config consent.

## Running

    cd Programs/swapsrv && cargo build --release
    ./target/release/swapsrv serve --config swapsrv.rdza
    ./target/release/swapsrv serve --token SECRET --allow-upload

Config `swapsrv.rdza` (.rdza format): `server { bind, root, token,
upload, audit_log }`. Module layout:
`modules/<name>/<version>/<file>` plus optional `module.rdza`
(`module { description, signature, language }`).

## Client

    swapsrv list
    swapsrv info <name>
    swapsrv get <name> [version] [-o FILE] [--translate]
    swapsrv put <file> --name NAME --version VERSION [--force]
                [--signature SIG] [--keep-extension]

Address: `SWAPSRV_URL`, `~/.swapsrv/config.rdza`, default
`http://127.0.0.1:7421`. Token: `SWAPSRV_TOKEN`.
Protocol is an HTTP/1.1 subset: `GET /`, `GET /module/<name>`,
`GET /module/<name>/<version>` with `X-Sha256`/`X-Signature`,
`PUT /module/<name>/<version>/<file>` with `X-Sha256`/`X-Force`.

## Rules

- Publishing needs token + `upload = true` or `--allow-upload`;
  otherwise read-only (403), no token is 401.
- No silent overwrite: existing version is 409, `--force` overrides.
  Bad SHA-256 is 400. Audit log records publish/download/auth-fail.
- **.rdza extension**: files output by rdza or cola and SWAPSRV
  modules get the `.rdza` extension by default (original name kept
  in `original_name` metadata). Opt out with `--keep-extension` or
  `RDZA_KEEP_EXTENSION=1`. Executables and source files untouched.
- LAN/Tor: localhost bind; expose an onion via external tor
  (`HiddenServicePort 80 127.0.0.1:7421`), writes always need auth.

## Integration with Programs/

| Program | Integration |
|---|---|
| ZLOM | `swapsrv` builtin (PATH or bundled), `SWAPSRV_URL`/`SWAPSRV_TOKEN`, `tor on` sets SOCKS5 proxy |
| RDZA | registry `rdza repo add swapsrv http://127.0.0.1:7421`, install via `swapsrv get`, publish via `swapsrv put`, artifacts default `.rdza` |
| COLA | `publish`/`fetch` actions in Cola.rdza call `swapsrv put/get`, build artifacts default `.rdza` |
| Translations | `language` metadata, `swapsrv get --translate` auto-translates foreign modules to Rust |

Snippets in `integration/`. Shared config: `Programs/SWAPSRV.arm21`,
`~/.swapsrv/config.rdza`, env `SWAPSRV_URL`/`SWAPSRV_TOKEN`.

Limits: HTTP/1.1 subset, no TLS/keep-alive, one artifact per version,
signature is a metadata field (Ed25519 verification in RDZA keyring).
Tests: `cargo test`.

## Security
See docs/audit.en.md. Token required off-localhost, upload needs token+consent, HMAC-SHA256 signature with signing_key, HTTP transport localhost/Tor/TLS proxy only.

## Own-server audit: nikto and burp

Own server only. Localhost by default; a non-localhost target requires
`--i-own-this-server` and `audit { own_server = true }` in
`~/.swapsrv/config.rdza`.

    swapsrv nikto [URL] [--i-own-this-server]
    swapsrv burp [--bind 127.0.0.1:8080] [--server ADDR] [--log FILE]

`nikto` checks security headers, HTTP methods, version disclosure,
dangerous paths and traversal, unauthenticated upload and TLS, with
recommendations; exit code 2 on FAIL. `burp` is a proxy audit of your
own traffic: forwards requests to SWAPSRV/registry, logs method, path,
status and timing, redacts tokens.

## Ready Rust artifacts

SWAPSRV stores not only sources and modules but also ready
libraries and binaries. Kinds: `source`, `rlib` (.rlib), `dylib`
(.so), `staticlib` (.a), `object` (.o), `binary`, `rdza-package`.
Several kinds may coexist under one name/version; per-artifact
metadata in `modules/<name>/<version>/meta/<file>.rdza`: kind,
platform, arch, rustc, abi, executable, sha256, signature. The
server validates magic bytes (ar for .rlib/.a, ELF for
.so/.o/binary, .rdza text for packages) and stores files 0644;
the client sets the executable bit only on request
(`--executable`).

    swapsrv put libwitaj.rlib --name witaj --version 1.0.0 \
        --platform linux-x86_64 --arch x86_64 --abi gnu
    swapsrv list --kind rlib --platform linux-x86_64
    swapsrv get witaj 1.0.0 --kind rlib --platform linux-x86_64
    swapsrv get witaj 1.0.0 --kind binary --executable

Note: .rlib ABI depends on the rustc version (metadata `rustc`,
filled automatically on put); COLA uses a ready .rlib directly as
`--extern`, RDZA installs binaries via
`rdza install swapsrv:name@version`, ZLOM publishes/fetches native
plugin .so files (`plugin publish|fetch`) and session artifacts
(`session publish|fetch`, rdza-package).
