# SWAPSRV security audit (2026-12-30)
Fixed: constant-time token compare; module list requires token when set;
read/write timeouts + header/body deadlines + 64-connection cap;
64 MB body / 16 KB header limits; strict HTTP validation (method, version,
duplicate Content-Length, chunked, incomplete body); percent-decoded
traversal and leading-dot names rejected; reserved module.rdza;
symlink escape refused via canonicalize; X-Sha256 required on publish;
signature now HMAC-SHA256-verified when signing_key configured
(require_signature enforces; unverified marked in metadata; HMAC is a
shared secret, not Ed25519); atomic write; audit-log sanitization;
client filename basename + response limits; non-localhost bind requires
token. Remaining: plain HTTP (localhost/Tor/TLS proxy only), no per-IP
auth rate limit. Regression tests in tests/integration.rs.
