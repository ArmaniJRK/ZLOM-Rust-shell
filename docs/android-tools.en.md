# Android tools: adb, fastboot, heimdall, usb_modeswitch, PuTTY

Tools for your own devices, integrated into ZLOM and COLA.
Binaries are not bundled: RDZA or pkg/apt installs them, the
wrappers look in `$ZLOM_TOOLS_DIR`/`$COLA_TOOLS_DIR`, PATH,
`~/.rdza/bin` and `$PREFIX/bin` (Termux).

## Install (RDZA)

```sh
rdza repo add termux https://raw.githubusercontent.com/ArmaniJRK/ZLOM-Rust-shell/main/repo/termux-index.json --priority 800 --transport https
rdza update
rdza install android-tools picocom
# or the narrow android/serial-only index:
rdza repo add android-tools https://raw.githubusercontent.com/ArmaniJRK/ZLOM-Rust-shell/main/repo/android-tools-index.json --priority 850 --transport https
rdza update
rdza install android-tools   # provides: adb, fastboot
```

`repo/android-tools-index.json` is a slice of the Termux index
(android-tools with `provides: [adb, fastboot]`, picocom,
minicom, screen, libusb, usbmuxd) with real .deb URLs and
SHA-256 sums.

Heimdall, usb_modeswitch and PuTTY/plink are not in the Termux
index; the repo carries upstream source-build descriptors:
`Programs/rdza/packages/{heimdall,usb-modeswitch,putty}/Cola.rdza`
(`cola build` + `cola install` in the package directory,
installs into `~/.rdza/bin`). On desktop, simpler:
`apt install heimdall-flash usb-modeswitch putty-tools`.

## ZLOM

```sh
android tools                  # what is present/missing, how to install
android devices                # adb + fastboot + USB (flash modes)
android install app.apk
android shell / logcat / reboot bootloader / push / pull
android switch -v 12d1 -p 14fe -J   # usb_modeswitch
flash devices                  # fastboot + heimdall detect
flash info                     # fastboot getvar all (read-only)
flash boot boot.img --dry-run
flash boot boot.img --confirm <serial>
flash heimdall BOOT boot.img --confirm <serial>
flash heimdall pit             # print-pit (read-only)
serial list
serial open /dev/ttyUSB0 115200
serial plink host              # SSH
serial plink --serial /dev/ttyACM0 115200
```

## COLA (builds APKs, so it gets android-tools too)

```sh
cola apk build|check           # cargo-apk as before
cola apk install [-s SERIAL] [--dry-run] [FILE.apk]
cola apk run [-s SERIAL] [--activity package/.MainActivity] [--dry-run]
cola android tools|devices|install|shell|logcat|reboot|push|pull
cola flash devices|info|PARTITION IMAGE [--confirm SERIAL] [--dry-run]
cola flash heimdall PARTITION IMAGE|pit
cola serial list|open [PORT] [BAUD]|plink HOST|--serial PORT [BAUD]
cola usb [switch -v VID -p PID ...]
```

`cola apk install` without a file builds the APK with cargo-apk
and installs via `adb install -r`; `cola apk run` adds
`adb shell am start -n <activity>` (activity from `--activity`,
AndroidManifest.xml or `[package.metadata.android] package`).

## Flashing safety

- Your own device only. Flashing requires `--confirm <serial>`
  matching the detected serial, or typing the serial
  interactively; `--dry-run` prints the command and the image
  SHA-256 and flashes nothing.
- Partitions from an allowlist only (boot, init_boot, recovery,
  vendor_boot, dtbo, vbmeta*, system, vendor, product, odm,
  super, userdata, cache, modem, abl/xbl/tz/hyp/keymaster/devcfg
  and uppercase Samsung names; `_a`/`_b` suffixes).
- Always rejected: `oem unlock`, `flashing unlock/lock`, FRP,
  `erase`, `format`, wipe, `disable-verity/verification`, slot
  switching, logical partitions, firehose/EDL. No lock bypasses;
  EDL 9008 is only detected in `android devices`.
- The image must exist and be non-empty; size, kind (boot
  image/AVB/dtbo/zip) and SHA-256 are printed before flashing.
