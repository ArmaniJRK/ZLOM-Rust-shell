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

Limits: HTTP/1.1 subset, no TLS/keep-alive; HMAC signature verified
with `signing_key`, otherwise a metadata field. Rate/transfer counters
are in-memory (reset on restart), quota from `owner` metadata persists.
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

## Replication between servers

Two SWAPSRV servers sync modules/artifacts via the
`GET /replication/manifest` endpoint (.rdza format: name, version,
file, size, SHA-256, kind/platform/arch/rustc/abi/executable/
signature/owner metadata). Pull fetches missing artifacts with the
exact `GET /module/<name>/<version>/<file>`, push sends local ones
via PUT preserving the exact file name. SHA-256 is verified before
storing (manifest + response header), identical artifacts are
skipped, different content under the same name/version/file is a
conflict — only `--force` overwrites. Atomic writes, 0644 files,
per-artifact metadata preserved.

    swapsrv replicate pull --server http://127.0.0.1:7422 --root modules
    swapsrv replicate push --server http://127.0.0.1:7422 --root modules
    swapsrv replicate sync --server http://127.0.0.1:7422 --root modules
    swapsrv replicate pull --name witaj --dry-run   # preview only

Token: `SWAPSRV_TOKEN` or `--token`. Push needs `upload = true` on
the remote server and a user token with publish permission (or the
legacy shared token). Disable the manifest with
`replication = false` in `server {}`. Exit code 2 on conflicts or
per-artifact failures (the rest still syncs). Replication never
deletes artifacts on the other side.
Note: pull/push is 1 manifest request + 1 per artifact, so the
replication user's `rate_per_minute` must accommodate that.

## Users and per-user limits

Besides the legacy shared `token`, the server accepts user accounts
with their own tokens, publish permission and limits. The
`limits {}` block holds defaults for everyone (including the shared
token and anonymous localhost), `user {}` fields override them.
A missing field means unlimited.

    limits {
        rate_per_minute = 120
        transfer_bytes_per_minute = 104857600
        max_artifact_bytes = 67108864
        quota_bytes = 1073741824
    }
    user {
        name = "alice"
        token = "long-alice-secret"
        upload = true
        rate_per_minute = 30
        quota_bytes = 10485760
    }
    user {
        name = "bob"
        token = "long-bob-secret"
        # upload defaults to false: download / replication pull only
    }

- `rate_per_minute` — requests/min (sliding 60 s window), over the
  limit `429` + `Retry-After`. Requests without a valid token count
  per IP when a default limit is set.
- `transfer_bytes_per_minute` — download+publish bytes/min, over
  the limit `429` + `Retry-After`.
- `max_artifact_bytes` — single artifact size on PUT and GET,
  over the limit `413`.
- `quota_bytes` — total bytes of the user's artifacts (`owner`
  metadata written on publish, preserved by replication), over the
  limit `507`. Force-overwriting your own file does not double-count;
  quota is checked under the publish lock.
- Publishing needs global `upload = true` AND the user's
  `upload = true` (the shared token keeps publish rights as before).
  The audit log records the user on publish/download/limit events.

## Security and Windows

- A module belongs to its first publisher (`owner`): another user
  cannot `--force`-overwrite it or add artifacts; the shared token
  acts as administrator.
- `X-Signature` binds module, version and body
  (`artifact_signature`); `require_signature = true` without
  `signing_key` is a config error, as are unknown config keys.
- PUT bodies are read only after authorization; HTTP headers are
  parsed strictly (CRLF only, no duplicate singletons).
- Windows (`x86_64-pc-windows-gnu`): builds; 0600/0700 modes and
  `O_NOFOLLOW` are Unix-only — on Windows symlink protection is a
  `symlink_metadata` check before writing (weaker, TOCTOU race
  possible), and `--run` looks up `.exe` programs in absolute
  PATH entries.

## Autostart and program/module index (0.2.0)

The server starts itself when any ecosystem program starts
(zlom, cx80, rdza, cola, mouldc, translate, zlom-ai,
zlom-edit/proc/db/dev/usb): the shared `swapsrv_autostart`
module health-checks 127.0.0.1:7421 (short timeout) and starts
a background daemon under a lock when the server is down
(pid/log in `~/.swapsrv/`, localhost-only bind by default).
Failure is a warning; the program runs on; skipped for
`-h`/`--version` and in tests. Disable with
`SWAPSRV_AUTOSTART=0` or `swapsrv autostart off`
(`autostart = false` in the config). Commands:
`swapsrv autostart status|on|off`, `swapsrv ensure`
(idempotent), `swapsrv stop` (only its own pidfile daemon,
process verified). SWAPSRV never autostarts itself. Autostart
works when the swapsrv binary is on PATH/beside the program.

Sharing index: `swapsrv index [--json] [--capability X]
[--search TEXT] [--format rdza]`, HTTP `GET /index`
(JSON/.rdza, filters) and `GET /health` on localhost. The
index holds ecosystem programs with versions, wrappers from
`Programs/wrappers/*.rdza` (capabilities, publish/subscribe,
autonomous; directory via `--wrappers`, config `wrappers`,
`SWAPSRV_WRAPPERS`) and published modules (kind/platform/
SHA-256/size), with a cache refreshed on change. Local reads
need no token only from loopback; publishing still needs a
token and consent. The index holds no secrets or home paths
and is local — not a public registry. Used by
`zlom wrapper discover`, `cx80 index` and the zlom-ai audit.
The daemon lives until `swapsrv stop`/restart; on Termux
Android may kill the background process.
