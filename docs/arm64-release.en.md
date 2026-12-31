# ARM64 release assets

Polski: [arm64-release.md](arm64-release.md)

ZLOM has two ARM64 assets, built by one script,
`scripts/build-arm64-release.sh`. They are not interchangeable:
`linux-aarch64` binaries link against glibc and do not run in
Termux (bionic), and `termux-aarch64` binaries do not run on a
plain ARM64 Linux.

| Asset | Target | Rust triple | Built where |
|---|---|---|---|
| `zlom-<version>-termux-aarch64.tar.gz` | Termux on an aarch64 phone | `aarch64-linux-android` | natively on the phone |
| `zlom-<version>-linux-aarch64.tar.gz` | ARM64 Linux | `aarch64-unknown-linux-gnu` | natively on aarch64 or cross from x86_64 |

`<version>` comes from `Programs/zlom/Cargo.toml` by default
(e.g. `0.6.0-alpha.1`); `--version` overrides it.

Each tarball contains a `zlom-<version>-<target>/` directory
with the `zlom rdza cola swapsrv mouldc translate` binaries
(the same core as the `linux-x86_64` asset), `man/` pages,
`install.sh`, `LICENSE` and `BUILD-INFO.txt` (target, triple,
host, rustc/cargo versions, build date). The
`--with-translations-pairs` option adds the 56
language2language programs from Translations and their man
pages.

## Building on the phone (Termux)

```sh
pkg install rust
bash scripts/build-arm64-release.sh --target termux-aarch64
```

Without `--target` the script detects Termux aarch64 itself
(`auto`). Assets land in `dist/arm64/` (`--out` overrides).

## Building Linux ARM64 (cross from x86_64)

You need rustup with the target and a cross linker.

```sh
rustup target add aarch64-unknown-linux-gnu
# Debian/Ubuntu:
sudo apt install gcc-aarch64-linux-gnu
bash scripts/build-arm64-release.sh --target linux-aarch64
```

A different linker:
`CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=...`. On an
aarch64 Linux machine the same target builds natively, with no
cross linker. `--target all` builds the targets possible on
the current host and skips the impossible ones with a message
(on a desktop it skips termux-aarch64, on the phone
linux-aarch64). `--dry-run` shows the plan and any toolchain
gaps without building anything. The script does not fake a
termux-aarch64 build from a desktop: that would need the
Android NDK and would not be a Termux asset.

Other options: `--offline` (cargo without network),
`--no-strip`, `--help`.

## Checksums

Next to the tarballs in the output directory:

- `zlom-<version>-<target>.tar.gz.sha256` — one asset's sum,
- `SHA256SUMS.txt` — sums of all assets in the directory
  (refreshed on every build, so after building both targets on
  two machines, merge the entries from both files).

Verify before installing:

```sh
sha256sum -c zlom-<version>-<target>.tar.gz.sha256
# or all at once:
sha256sum -c SHA256SUMS.txt
```

Attach the tarball to a release together with its `.sha256`
and `SHA256SUMS.txt`.

## Install

```sh
tar xzf zlom-<version>-<target>.tar.gz
cd zlom-<version>-<target>
./install.sh
```

`install.sh` copies the binaries to `$PREFIX/bin` in Termux or
`~/.local/bin` on Linux (`ZLOM_INSTALL_DIR` overrides) and the
man pages to the matching `share/man/man1`. It refuses to
install an asset that does not match the architecture or
environment (e.g. linux-aarch64 in Termux);
`ZLOM_FORCE_INSTALL=1` forces it, at your own risk.
Check: `zlom --version; rdza -h; cola -h`.

## CI

`.gitlab-ci.yml` (the workflow is still `when: never` — no
GitLab compute minutes, nothing runs until CI is enabled):

- the `testy-platformy` matrix has a `linux-aarch64` entry
  (`cargo check --target aarch64-unknown-linux-gnu`),
- the `build-arm64-linux` job (matrix `CEL: [linux-aarch64]`)
  cross-compiles the asset on an x86_64 runner
  (`gcc-aarch64-linux-gnu` + rustup target) and publishes the
  tarball, `.sha256` and `SHA256SUMS.txt` as artifacts; it runs
  on a tag or manually from main,
- the `build-arm64-termux` job (matrix `CEL: [termux-aarch64]`)
  is prepared for a self-hosted runner from Termux
  (tag `termux-aarch64`, manual on a tag only). Without such a
  runner, the termux asset is built on the phone and attached
  to the release by hand.

There is no `.github/workflows` in this repo, so GitHub
Actions does not build the ARM64 assets; if a workflow is
added later, the equivalent is an `ubuntu-latest` job with the
same steps as `build-arm64-linux`.

## Verification status

The script passed `bash -n`, `--help` and `--dry-run` for both
targets, plus a packaging test (tarball, checksums,
`install.sh`) against a cargo stub. A real linux-aarch64
cross-build and an on-phone build have not been run in this
environment yet (no cross toolchain on the build machine), so
the first ARM64 assets need to be built and run on the target
device before being published as tested.
