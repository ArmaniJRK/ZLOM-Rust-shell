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
