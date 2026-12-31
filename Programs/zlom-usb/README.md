# ZLOM-USB — urządzenia USB

[English](README.en.md)

Zarządzanie urządzeniami USB środowiska ZLOM: lista z
`/sys/bus/usb/devices` wzbogacona o nazwy z `lsusb` (gdy jest
w PATH), szczegóły urządzenia, wykrywanie Androida (ADB/fastboot),
Heimdalla (tryb download Samsunga) i modemów do `usb_modeswitch`,
mount/umount/eject nośników removable przez `udisksctl`, helper
modeswitch oraz format za podwójnym potwierdzeniem. Rdzeń Rust
plus rdzeń MOULD obok niego (jak w SWAPSRV):
`zlom-usb mould check|info|emit|run plik.mould`. Zero zależności
poza własnymi crate'ami `mould` i `translations`.

Program **nie flashuje telefonów** — `adb`/`fastboot`/`heimdall`
są tylko wykrywane (urządzenie + obecność narzędzia w PATH).

## Użycie

    cd Programs/zlom-usb && cargo build --release
    zlom-usb list                      # wszystkie urządzenia USB
    zlom-usb list --storage            # tylko pamięć masowa
    zlom-usb list --android            # tylko Android/fastboot/Heimdall
    zlom-usb list --removable          # z nośnikiem removable
    zlom-usb info 1-2                  # selektor: nazwa sysfs, vid:pid,
    zlom-usb info 0781:5567            # bus:dev, numer seryjny, /dev/sdb1
    zlom-usb block                     # nośniki removable/USB
    zlom-usb detect                    # ADB/fastboot/Heimdall/modem + narzędzia
    zlom-usb tools                     # lsusb/udisksctl/adb/fastboot/...
    zlom-usb --json list               # wyjście JSON: {"ok":true,"result":...}

## Nośniki removable (udisksctl)

    zlom-usb mount /dev/sdb1           # pyta o wpisanie /dev/sdb1
    zlom-usb mount /dev/sdb1 --yes     # bez pytania (skrypty)
    zlom-usb umount /dev/sdb1 --yes
    zlom-usb eject /dev/sdb --yes      # power-off dysku (udisksctl,
                                       # awaryjnie eject)
    zlom-usb mount /dev/sdb1 --dry-run # tylko pokazuje komendę

Bez terminala i bez `--yes` akcja jest odrzucana — skrypt nie
zgadnie zgody. Eject partycji sprowadza do całego dysku i odmawia,
gdy cokolwiek z niego jest jeszcze zamontowane.

## Modeswitch i format

    zlom-usb modeswitch 12d1:1446 --dry-run
    zlom-usb modeswitch 12d1:1446 --yes
    zlom-usb modeswitch 19d2:2000 --eject --yes
    zlom-usb modeswitch 1-4 --message-content 5553424312345678 --yes
    zlom-usb modeswitch 1-4 --config /etc/usb_modeswitch.d/12d1:1446 --yes

Znane modemy (Huawei/ZTE/Alcatel/Qualcomm/Sony/Sierra zgłaszające
się najpierw jako pamięć) dostają swoją flagę `usb_modeswitch`;
nieznane wymagają jawnego `--message-content HEX`, `--config PLIK`
albo `--eject` — program nie zgaduje komunikatu przełączającego.

    zlom-usb format /dev/sdb1 --fs vfat --label PENDRIVE \
        --confirm-device /dev/sdb1 --dry-run
    zlom-usb format /dev/sdb1 --fs ext4 --confirm-device /dev/sdb1
    # potem trzeba jeszcze ręcznie wpisać: FORMAT /dev/sdb1

Format kasuje wszystkie dane. Wymaga `--confirm-device` zgodnego
co do znaku z urządzeniem **oraz** wpisania `FORMAT /dev/...`
w terminalu; samo `--yes` świadomie nie wystarcza. Systemy plików:
`ext4`, `vfat`, `exfat`, `ntfs` (przez `mkfs.*`).

## Bezpieczeństwo

- Mount/umount/eject/format tylko dla nośników **removable albo
  pod USB**; dysk systemowy i krytyczne punkty montowania (`/`,
  `/boot`, `/usr`, `/home`, ...) są odrzucane zawsze.
- Nazwy urządzeń blokowych są walidowane (`sd*`, `mmcblk*`,
  `nvme*`, `sr*`); ścieżki, `..`, `loop`/`dm`/`md` odpadają.
- Komendy zewnętrzne idą bez shella, z limitem czasu 60 s
  i wyjścia 1 MiB; program sam nie podnosi uprawnień (modeswitch
  i format zwykle wymagają roota — uruchom go świadomie przez sudo).

## Rdzeń MOULD

    zlom-usb mould check examples/usb.mould
    zlom-usb mould info examples/usb.mould
    zlom-usb mould emit examples/usb.mould   # wygenerowany Rust
    zlom-usb mould run examples/usb.mould    # kompilacja rustc + uruchomienie

## Źródła danych i limity

- Linux sysfs: `/sys/bus/usb/devices`, `/sys/class/block`,
  `/proc/mounts`. Nadpisanie env (testy/Termux/chroot):
  `ZLOM_USB_SYSFS`, `ZLOM_USB_BLOCK_SYSFS`, `ZLOM_USB_MOUNTS`.
  W Termux na Androidzie sysfs USB bywa niedostępne — wtedy lista
  jest pusta i program mówi o tym wprost.
- `lsusb` tylko wzbogaca nazwy; bez niego działa sam sysfs.
- Klasyfikacja ADB/fastboot/Heimdall/modem to heurystyka
  (VID:PID, napisy, interfejs FF/42/01 = ADB, FF/42/03 = fastboot),
  nie pewnik — wynik jest wykryciem, nie faktem.
- Mount/umount wymaga `udisksctl` (i działającego udisks2/dbus);
  eject ma awaryjny fallback na `eject`. Brak MTP/PTP (pliki
  z telefonu), brak autoryzacji/deautoryzacji urządzeń.

Man: `man/zlom-usb.1`. Testy: `cargo test`.
