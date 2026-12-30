# COLA native builder
Projects with a Cola.rdza/Cargo.rdza manifest (package block) build
natively via rustc, no Cargo.toml. Cargo.toml is generated only
with --compat-cargo (legacy opt-in). Path dependencies build
recursively to rlib, swapsrv: deps are fetched from SWAPSRV,
incremental fingerprint cache, cola.lock.rdza lockfile, build.rs
with clean env and 60 s timeout. Commands build/check/test/run/
clean/doc/fmt/clippy. Honest limits: no crates.io ecosystem,
registry proc-macros or cargo workspaces; APK packaging still
needs Android tools or cola apk via cargo-apk.
