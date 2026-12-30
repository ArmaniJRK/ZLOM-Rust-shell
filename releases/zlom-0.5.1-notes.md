# ZLOM 0.5.1 — notatki wydania / release notes

PL: Wydanie bezpieczeństwa i funkcji po 0.5.0. Inteligentne
podpowiedzi, multiplekser mux, sandbox full/limits/off, Plugin
API 2.0 (manifesty .rdza, pluginy Python/Rust/native, uprawnienia,
izolacja per plugin), narzędzia Doctor/Watch/Session/Sysmon oraz
hardening host.fs.read/write i host.exec (ścieżki kanoniczne,
O_NOFOLLOW, zapis atomowy, allowlista exec_allow, limity wyjścia,
timeout grupy procesów). Testy: ZLOM 216, Translations 45,
SWAPSRV 24 zielone lokalnie; RDZA do przetestowania w Termuxie
(lockfile v4 wymaga nowszego cargo niż 1.75).

EN: Security and feature release after 0.5.0. Smart suggestions,
mux multiplexer, sandbox full/limits/off, Plugin API 2.0
(.rdza manifests, Python/Rust/native plugins, permissions,
per-plugin isolation), Doctor/Watch/Session/Sysmon tools and
host.fs.read/write + host.exec hardening (canonical paths,
O_NOFOLLOW, atomic writes, exec_allow allowlist, output caps,
process-group timeout). Tests: ZLOM 216, Translations 45,
SWAPSRV 24 green locally; RDZA to test in Termux (lockfile v4
needs newer cargo than 1.75).

Budowanie / build:
  cd Programs/zlom && cargo build --release
