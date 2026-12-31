# Security — boundaries and audit

Full reports in each program's docs/audit.md. Program
responsibility map: [docs/architektura.en.md](docs/architektura.en.md).

## Security boundaries — what protects, and what does NOT

| Mechanism | What it gives | What it does NOT provide |
|---|---|---|
| Destructive-command guard (ZLOM) | a brake against mistakes: asks/warns on `rm -rf /`, `mkfs`, `dd of=/dev/...` and similar simple commands after expansion | NOT a sandbox; does not see inside scripts or other programs; a program run from the shell acts with the user's privileges and can do anything the user can |
| `--sandbox=full` | namespace/chroot/seccomp isolation (ZLOM native, RDZA bubblewrap) where the platform allows; unavailable = clear error, never a silent downgrade | usually does NOT work in Termux/Android (SELinux); does not protect against bugs in the namespace mechanism itself; covers only the flagged script/build, not the whole session |
| `--sandbox=limits` | resource rlimits, timeout, clean environment on request | does NOT provide system isolation: same user, filesystem and network; code can see and change the user's files |
| `--sandbox=off` | explicit no restrictions, a conscious choice | restricts nothing |
| ZLOM plugins (manifest permissions) | declared fs_read/fs_write/network/exec/env, validation, per-plugin `sandbox = "full\|limits\|off"` | a native `.so` plugin with `--trust-native` runs without isolation inside the shell process; Python/Rust plugin permissions are enforced by the shim/sandbox, not the kernel, unless `full` is chosen |
| SWAPSRV wrappers | manifest, capabilities, token and consent for publishing, index from loopback only | a wrapper is an ordinary user program; capabilities are a declaration and contract, not kernel enforcement |
| SWAPSRV | localhost bind by default, write token, module SHA-256, limits and rate limiting | HTTP without TLS: the token is readable on the LAN if you expose the server beyond localhost; module index is TOFU without a trusted-key signature |
| zlom-ai (audit, CX80 guard) | offline heuristics: OK/WARN/BLOCK verdicts, module tests, binary metadata (meth), ClamAV/auditd/Wazuh/OpenDKIM summaries | NOT an antivirus, SIEM or sandbox; pattern scanning can be evaded; quality depends on the tools and rules it summarises |
| `translate --run`, `cola run`, auto-translation | private 0700 temp directory, warning before running | translated/built code runs with the user's privileges; this is not isolation |

General rule: a shell cannot isolate the programs it runs.
Isolation comes only from `--sandbox=full` where the platform
allows it, and only for the script/build it covers.

## Audit 2026-12-30
Sandbox user choice
--sandbox=full|limits|off in ZLOM and RDZA/COLA: full isolation
(namespaces/chroot/seccomp) or a clear error, never silent downgrade;
limits = rlimits/timeout/clean env; off = explicit. Termux/Android
usually cannot do full. Key fixes: SWAPSRV auth/timeouts/traversal/HMAC;
ZLOM guard bypasses, startup-file trust, env injection; RDZA archive
extraction, index signature cache bypass, redirect downgrade;
Translations stack overflow, code-generation injection, --run safety.

## Hardening 2026-12-31 (all applications)
- ZLOM: relative PATH entries no longer execute cwd binaries; mux guest
  cannot spawn owner shells; plugin permissions.env really validated,
  host-exec not matched by basename, FS prefixes canonicalized; flash
  --confirm bound to the detected device, fastboot always -s; doctor
  does not run tools from untrusted repos; sandbox full closes fd>=1024
  (close_range), privilege-drop failures abort; session restore filters
  env (LD_PRELOAD/PATH/HOME/tokens); DoS caps instead of silent truncation.
- RDZA/COLA: native COLA builder honours the sandbox (--sandbox=full was
  silently ignored), build.rs directives validated (rustc-flags only
  -l/-L, dangerous rustc-env rejected), cache cannot poison rustc;
  SWAPSRV deps/modules require SHA-256; lockfile read and written
  atomically without symlinks; crates.io download/unpack caps,
  HTTPS-only redirects, resolver step budget; chimera artifacts stay
  inside the project; maltego CSV/formula escaping; autopsy/meth
  regular files only, caps, JSON/ANSI escaping; adb activity injection
  closed. Chimera/autopsy/maltego test coverage added.
- SWAPSRV: module ownership (foreign --force rejected), signature binds
  module+version+body, missing key never accepts a signature; body read
  after authorization; header smuggling rejected; loopback by resolved
  address, not name prefix; rate limiting with auth-failure throttling;
  atomic no-symlink writes, audit 0600; streaming instead of whole files.
- MOULD: capabilities cannot be bypassed via class-field defaults,
  aliases or glob imports; import/generics/REPL caps; private temp,
  no-symlink outputs, rustc only from absolute PATH, env secret scrub.
- Translations: Mould emit validates IR (no identifier/comment
  injection), capabilities not laundered from user names, helpers not
  shadowed, --run forwards args and scrubs env.
- Windows: all projects pass cargo check x86_64-pc-windows-gnu;
  ZLOM mux/TUI/sandbox and RDZA full degrade with a clear error, never
  silently; 0600/O_NOFOLLOW are Unix-only (Windows: check-then-write,
  TOCTOU possible).
- .gitignore keeps keys/secrets (*.key, *.pem, .env, keys/) out.
- Tests: ZLOM 331, RDZA 208, SWAPSRV 56, MOULD 40, Translations 79.
  Residual: SWAPSRV HTTP token cleartext (LAN/Tor/TLS proxy), module
  index without trusted-key signature (TOFU), limits is not FS/network
  isolation, cola run/--run execute with user privileges, Windows is
  compile-checked only, not tested on hardware.
