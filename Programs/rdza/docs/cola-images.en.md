# COLA disk images: cola img / cola iso

COLA builds `.img` and `.iso` images from a directory, verifies
them and shows information. RDZA installs image contents:
`rdza install ./file.img` or `rdza install ./file.iso`
(it installs the files as a package, it does not write the image
to a device; use `cola flash` for your own device).

## cola img

    cola img build DIR -o FILE.img [--fs fat|fat16|fat32|ext4]
                   [--size 64M] [--label NAME] [--partitioned]
                   [--bootable] [--bootloader FILE] [--force]
                   [--no-checksum]
    cola img verify FILE.img [--sha256 SUM] [--no-checksum]
    cola img info FILE.img

- FAT16/FAT32 are built natively in Rust (VFAT long names), no
  external tools. `--fs fat` picks FAT16, or FAT32 above 256 MiB
  of contents. The default size fits the contents (16 MiB minimum,
  64 MiB for FAT32); `--size` takes e.g. `64M`, `1G` (whole MiB).
- ext4 delegates to `mke2fs -d` from e2fsprogs (Termux:
  `pkg install e2fsprogs`, Debian: `apt install e2fsprogs`, or
  the `COLA_MKE2FS` variable). A missing tool is a clear error.
- `--partitioned` adds an MBR table, partition at 1 MiB
  (type 0x06 FAT16, 0x0C FAT32, 0x83 ext4).
- `--bootable` with `--partitioned` marks the partition active
  and embeds MBR code; without `--partitioned` it embeds
  filesystem boot-sector code. `--bootloader FILE` is your own
  code (MBR max 446 B, FAT max 420 B, ext4 max 1024 B); without
  it a built-in stub prints a BIOS message. The stub alone does
  not load an operating system.
- Symlinks and special files in the source tree are rejected.

## cola iso

    cola iso build DIR -o FILE.iso [--label NAME] [--bootable]
                   [--boot-image FILE] [--efi-image FILE] [--force]
                   [--no-checksum]
    cola iso verify FILE.iso [--sha256 SUM] [--no-checksum]
    cola iso info FILE.iso

ISO9660 + Joliet is built natively in Rust (8.3 names in the
primary tree, original names in Joliet). `--bootable` adds
El Torito: `--boot-image` is a BIOS image (e.g. isolinux.bin,
floppy emulation detected by size), `--efi-image` a UEFI image.
The path may point inside the source tree or to an external file
(added to the root as BOOT.IMG/EFIBOOT.IMG). Without options COLA
detects `isolinux/isolinux.bin` and `EFI/BOOT/BOOTX64.EFI` in the
tree; if none is found, `--bootable` fails with a hint.

## Checksums and verification

`build` writes `FILE.sha256` next to the image (unless
`--no-checksum`) and prints the SHA-256. `verify` checks the
structure (FAT chains and directories, ISO descriptors,
directories and extents, ext4 superblock) and the checksum from
`--sha256` or the `.sha256` file. `info` prints format, size,
label, bootability and SHA-256.

## Installing with RDZA

`rdza install ./file.img|./file.iso` extracts the contents
(FAT and ISO natively, ext4 via `debugfs` from e2fsprogs) with
path and limit validation, like other archives. An image with an
`rdza.rdza` manifest in its root installs under that name and
version; without one a synthetic manifest is created.
