# Security audit 2026-12-30
Full reports in each program's docs/audit.md. Sandbox user choice
--sandbox=full|limits|off in ZLOM and RDZA/COLA: full isolation
(namespaces/chroot/seccomp) or a clear error, never silent downgrade;
limits = rlimits/timeout/clean env; off = explicit. Termux/Android
usually cannot do full. Key fixes: SWAPSRV auth/timeouts/traversal/HMAC;
ZLOM guard bypasses, startup-file trust, env injection; RDZA archive
extraction, index signature cache bypass, redirect downgrade;
Translations stack overflow, code-generation injection, --run safety.
