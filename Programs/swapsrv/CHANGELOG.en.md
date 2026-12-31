# Changelog

## 0.2.0

- Autostart: the server starts itself when ecosystem programs
  start (shared swapsrv_autostart module in every program,
  127.0.0.1:7421 health check, daemon under a lock, pid/log in
  ~/.swapsrv/, localhost bind by default, failure = warning).
  Commands autostart status|on|off, ensure, stop. Disable with
  SWAPSRV_AUTOSTART=0 / autostart = false in the config.
- Program/module index: GET /index (JSON/.rdza, capability/
  search filters) and GET /health; ecosystem programs with
  versions, Programs/wrappers/*.rdza wrappers, published
  modules (kind/platform/SHA-256/size), cache with refresh.
  swapsrv index command; local reads need no token only from
  loopback, publishing still token + consent, index secret-free.

## 0.1.0

- SWAPSRV: bidirectional module/library server in Rust, zero
  dependencies beyond Translations. TCP localhost 127.0.0.1:7421,
  HTTP/1.1 subset: list, JSON metadata, download with SHA-256,
  PUT publishing with token and config consent, no silent
  overwrite (409/--force), audit log.
- Client swapsrv list/info/get/put, SWAPSRV_URL/SWAPSRV_TOKEN,
  ~/.swapsrv/config.rdza, get --translate (Translations).
- .rdza extension by default for rdza/cola artifacts and SWAPSRV
  modules, opt out --keep-extension / RDZA_KEEP_EXTENSION=1.
- Integration: swapsrv builtin in ZLOM, RDZA/COLA/ZLOM snippets,
  Programs/SWAPSRV.arm21 descriptor.

## Unreleased

- Server replication: GET /replication/manifest (.rdza, SHA-256+metadata), swapsrv replicate pull|push|sync [--name] [--force] [--dry-run], exact GET /module/<name>/<version>/<file>, conflicts without silent overwrite, no deletes; users and per-user/token limits: limits {} and user { name, token, upload } config blocks, rate_per_minute/transfer_bytes_per_minute (429+Retry-After), max_artifact_bytes (413), quota_bytes from owner metadata (507), per-user publish permission.

- Ready Rust artifacts: rlib/dylib/staticlib/object/binary/rdza-package beside sources, kind/platform/arch/rustc/abi/executable metadata, list/get filters, magic-byte validation, safe executable bit; COLA (ready .rlib), RDZA (install swapsrv:), ZLOM (plugin/session publish|fetch) integration.

- nikto audit and burp proxy-audit of your own server, security
  headers; audit hardening: constant-time token, connection/body
  limits, traversal/symlinks, verified HMAC signatures, module
  list requires a token (docs/audit.md).

- nikto audit and burp proxy audit of your own server, security headers in responses.
- Security audit fixes: constant-time token, timeouts/limits, protocol validation, traversal/symlink, required X-Sha256, HMAC signature verification, atomic write.
