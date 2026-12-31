# Changelog

## 0.1.0

- ZLOM-USB: new USB device management program, Rust core plus a
  MOULD core beside it (swapsrv pattern, depends on `../mould` and
  `../../Translations`, `zlom-usb mould check|info|emit|run` command).
- Device listing from `/sys/bus/usb/devices` enriched with names
  from `lsusb` when it is in PATH (`list [--removable|--storage|
  --android]`), `info <selector>` (sysfs name, vid:pid, bus:dev,
  serial, /dev/...), `block` (removable/USB media from
  /sys/class/block and /proc/mounts), `--json` output.
- Detection of Android ADB / fastboot / Heimdall (Samsung download)
  and modeswitch modems by VID:PID, strings and interfaces
  (FF/42/01, FF/42/03): `detect`, `tools` (lsusb/udisksctl/
  usb_modeswitch/adb/fastboot/heimdall/eject/lsblk). No flashing.
- Mount/umount/eject of removable media via udisksctl (eject:
  power-off, `eject` as fallback) with confirmation by typing the
  device or `--yes`, plus `--dry-run`; without a terminal and
  without `--yes` the action is refused.
- `modeswitch` helper: known Huawei/ZTE/Alcatel/Qualcomm/Sony/
  Sierra modems get their usb_modeswitch flag, unknown ones require
  `--message-content HEX`, `--config FILE` or `--eject`.
- `format --fs ext4|vfat|exfat|ntfs [--label ...]`: removable/USB
  media only, unmounted, `--confirm-device /dev/...` matching the
  device exactly plus typing `FORMAT /dev/...` by hand; `--yes`
  alone does not suffice. The system disk and critical mountpoints
  are always refused.
- `-h`/`--help`, `--version`, man/zlom-usb.1, README and CHANGELOG
  in PL+EN, Cargo.toml + Cargo.rdza, examples/usb.mould example.
