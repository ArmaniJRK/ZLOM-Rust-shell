# Changelog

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

- Ready Rust artifacts: rlib/dylib/staticlib/object/binary/rdza-package beside sources, kind/platform/arch/rustc/abi/executable metadata, list/get filters, magic-byte validation, safe executable bit; COLA (ready .rlib), RDZA (install swapsrv:), ZLOM (plugin/session publish|fetch) integration.

- nikto audit and burp proxy-audit of your own server, security
  headers; audit hardening: constant-time token, connection/body
  limits, traversal/symlinks, verified HMAC signatures, module
  list requires a token (docs/audit.md).

- nikto audit and burp proxy audit of your own server, security headers in responses.
- Security audit fixes: constant-time token, timeouts/limits, protocol validation, traversal/symlink, required X-Sha256, HMAC signature verification, atomic write.
