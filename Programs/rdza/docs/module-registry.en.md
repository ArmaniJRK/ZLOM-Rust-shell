# Module Registry

Library/module/artifact registry (.rlib/.so/.a/.o/binary/.rdza/source)
backed by SWAPSRV and RDZA repositories.

rdza module search <text> [--kind K] [--platform P]
rdza module list [--remote]
rdza module info <name>
rdza module install <name[@version]>... [--kind K] [--platform P]
rdza module update [name...]
rdza module publish <file> --name N --version V [--kind K] [--platform P] [--key-file K] [--force]
rdza module sign <file> --key-file K [-o sig]
rdza module verify <file> --signature SIG --key-file K

Server: SWAPSRV_URL (default http://127.0.0.1:7421), SWAPSRV_TOKEN.
Installed modules: ~/.rdza/modules/<name>/<version>/ with module.rdza
metadata. Downloads verify SHA-256.

Signatures: HMAC-SHA256 (hmac-sha256:<hex>, SWAPSRV-compatible) or
Ed25519 (.pem key via openssl pkeyutl, ed25519:<hex>). Repository
index Ed25519 verification unchanged.

# Universal FFI

Shared .so calling layer: Programs/common/ffi.rs, copy in rdza.
C ABI descriptor in .rdza, types i32/i64/f64/bool/string/bytes/ptr/void,
max 4 args, f64 as sole arg or return.

rdza ffi info|call|gen <descriptor.rdza> [function] [args...]

Example: examples/ffi/. Calling foreign code is inherently unsafe:
the descriptor must match the real signature; load only trusted,
signed libraries (rdza module verify).
