# RDZA repository index

`index.json` is the real RDZA package repository index for the ZLOM
ecosystem prereleases: zlom, rdza, cola, mould, translations and
swapsrv. Package archives are the GitHub release assets of
`ArmaniJRK/ZLOM-Rust-shell`; each entry carries the SHA-256 from the
matching `releases/*/SHA256SUMS.txt`.

Add it to RDZA:

```sh
rdza repo add main https://raw.githubusercontent.com/ArmaniJRK/ZLOM-Rust-shell/main/repo/index.json --priority 1000 --transport https
rdza update
rdza search zlom
```

The index is currently unsigned, so RDZA prints an unsigned-index
warning. Do not add it with `--signed` until an Ed25519 signature and
trusted key are published. Binaries are linux-x86_64 prereleases; on
Android/Termux build from source.

## Termux index

`termux-index.json` is the whole Termux apt repository (aarch64,
thousands of .deb packages) converted to the RDZA index format by
`scripts/termux-to-rdza-index.py`. Refresh it with:

```sh
python3 scripts/termux-to-rdza-index.py
```

Add it to RDZA:

```sh
rdza repo add termux https://raw.githubusercontent.com/ArmaniJRK/ZLOM-Rust-shell/main/repo/termux-index.json --priority 800 --transport https
rdza update
rdza search git
rdza info curl
```

Debian versions and names are normalized to RDZA rules (epoch stripped,
semver padded, `libc++` becomes `libc-plus-plus`); the original Termux
name and version stay in the description. The index is unsigned.

## Android tools index

`android-tools-index.json` is a narrow slice of the Termux index
with the android/serial tools: android-tools (`provides: [adb,
fastboot]`), picocom, minicom, screen, libusb, usbmuxd — real
.deb URLs and SHA-256 sums from `termux-index.json`.

```sh
rdza repo add android-tools https://raw.githubusercontent.com/ArmaniJRK/ZLOM-Rust-shell/main/repo/android-tools-index.json --priority 850 --transport https
rdza update
rdza install android-tools picocom
```

Heimdall, usb_modeswitch and PuTTY/plink are not in the Termux
index; source-build descriptors live in
`Programs/rdza/packages/{heimdall,usb-modeswitch,putty}/`.
See `docs/android-tools.md`.
