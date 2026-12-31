# ZLOM-USB — USB devices

[Polski](README.md)

USB device management for the ZLOM environment: listing from
`/sys/bus/usb/devices` enriched with names from `lsusb` (when it
is in PATH), device details, detection of Android (ADB/fastboot),
Heimdall (Samsung download mode) and modems for `usb_modeswitch`,
mount/umount/eject of removable media via `udisksctl`, a
modeswitch helper, and formatting behind a double confirmation.
Rust core plus a MOULD core beside it (as in SWAPSRV):
`zlom-usb mould check|info|emit|run file.mould`. Zero dependencies
beyond the in-repo `mould` and `translations` crates.

The program **does not flash phones** — `adb`/`fastboot`/`heimdall`
are only detected (the device plus tool presence in PATH).

## Usage

    cd Programs/zlom-usb && cargo build --release
    zlom-usb list                      # all USB devices
    zlom-usb list --storage            # mass storage only
    zlom-usb list --android            # Android/fastboot/Heimdall only
    zlom-usb list --removable          # with removable media
    zlom-usb info 1-2                  # selector: sysfs name, vid:pid,
    zlom-usb info 0781:5567            # bus:dev, serial, /dev/sdb1
    zlom-usb block                     # removable/USB block devices
    zlom-usb detect                    # ADB/fastboot/Heimdall/modem + tools
    zlom-usb tools                     # lsusb/udisksctl/adb/fastboot/...
    zlom-usb --json list               # JSON output: {"ok":true,"result":...}

## Removable media (udisksctl)

    zlom-usb mount /dev/sdb1           # asks you to type /dev/sdb1
    zlom-usb mount /dev/sdb1 --yes     # no prompt (scripts)
    zlom-usb umount /dev/sdb1 --yes
    zlom-usb eject /dev/sdb --yes      # disk power-off (udisksctl,
                                       # eject as fallback)
    zlom-usb mount /dev/sdb1 --dry-run # only prints the command

Without a terminal and without `--yes` the action is refused — a
script cannot guess consent. Ejecting a partition resolves to the
whole disk and refuses while anything from it is still mounted.

## Modeswitch and format

    zlom-usb modeswitch 12d1:1446 --dry-run
    zlom-usb modeswitch 12d1:1446 --yes
    zlom-usb modeswitch 19d2:2000 --eject --yes
    zlom-usb modeswitch 1-4 --message-content 5553424312345678 --yes
    zlom-usb modeswitch 1-4 --config /etc/usb_modeswitch.d/12d1:1446 --yes

Known modems (Huawei/ZTE/Alcatel/Qualcomm/Sony/Sierra first
appearing as storage) get their `usb_modeswitch` flag; unknown ones
require an explicit `--message-content HEX`, `--config FILE` or
`--eject` — the program does not guess the switch message.

    zlom-usb format /dev/sdb1 --fs vfat --label PENDRIVE \
        --confirm-device /dev/sdb1 --dry-run
    zlom-usb format /dev/sdb1 --fs ext4 --confirm-device /dev/sdb1
    # then you must also type by hand: FORMAT /dev/sdb1

Formatting erases all data. It requires `--confirm-device` matching
the device exactly **and** typing `FORMAT /dev/...` in the
terminal; `--yes` alone deliberately does not suffice. Filesystems:
`ext4`, `vfat`, `exfat`, `ntfs` (via `mkfs.*`).

## Safety

- Mount/umount/eject/format only for media that are **removable or
  on USB**; the system disk and critical mountpoints (`/`, `/boot`,
  `/usr`, `/home`, ...) are always refused.
- Block device names are validated (`sd*`, `mmcblk*`, `nvme*`,
  `sr*`); paths, `..`, `loop`/`dm`/`md` are rejected.
- External commands run without a shell, with a 60 s timeout and a
  1 MiB output cap; the program never elevates privileges itself
  (modeswitch and format usually need root — run it via sudo
  deliberately).

## MOULD core

    zlom-usb mould check examples/usb.mould
    zlom-usb mould info examples/usb.mould
    zlom-usb mould emit examples/usb.mould   # generated Rust
    zlom-usb mould run examples/usb.mould    # rustc compile + run

## Data sources and limits

- Linux sysfs: `/sys/bus/usb/devices`, `/sys/class/block`,
  `/proc/mounts`. Env overrides (tests/Termux/chroot):
  `ZLOM_USB_SYSFS`, `ZLOM_USB_BLOCK_SYSFS`, `ZLOM_USB_MOUNTS`.
  Under Termux on Android USB sysfs is often unavailable — the list
  is then empty and the program says so plainly.
- `lsusb` only enriches names; without it plain sysfs is used.
- ADB/fastboot/Heimdall/modem classification is a heuristic
  (VID:PID, strings, interface FF/42/01 = ADB, FF/42/03 =
  fastboot), not a certainty — the result is a detection, not a fact.
- Mount/umount needs `udisksctl` (and a working udisks2/dbus);
  eject falls back to `eject`. No MTP/PTP (phone files), no device
  authorize/deauthorize.

Man: `man/zlom-usb.1`. Tests: `cargo test`.
