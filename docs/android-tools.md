# Android-tools: adb, fastboot, heimdall, usb_modeswitch, PuTTY

Narzędzia do własnych urządzeń, wkomponowane w ZLOM i COLA.
Binarki nie są bundlowane: instaluje je RDZA albo pkg/apt,
wrappery szukają ich w `$ZLOM_TOOLS_DIR`/`$COLA_TOOLS_DIR`,
PATH, `~/.rdza/bin` i `$PREFIX/bin` (Termux).

## Instalacja (RDZA)

```sh
rdza repo add termux https://raw.githubusercontent.com/ArmaniJRK/ZLOM-Rust-shell/main/repo/termux-index.json --priority 800 --transport https
rdza update
rdza install android-tools picocom
# albo wąski indeks tylko z narzędziami android/serial:
rdza repo add android-tools https://raw.githubusercontent.com/ArmaniJRK/ZLOM-Rust-shell/main/repo/android-tools-index.json --priority 850 --transport https
rdza update
rdza install android-tools   # provides: adb, fastboot
```

`repo/android-tools-index.json` to wycinek indeksu Termuxa
(android-tools z `provides: [adb, fastboot]`, picocom, minicom,
screen, libusb, usbmuxd) z prawdziwymi URL-ami .deb i SHA-256.

Heimdall, usb_modeswitch i PuTTY/plink nie ma w indeksie
Termuxa; w repo są deskryptory builda ze źródeł upstream:
`Programs/rdza/packages/{heimdall,usb-modeswitch,putty}/Cola.rdza`
(`cola build` + `cola install` w katalogu pakietu, instalacja
do `~/.rdza/bin`). Na desktopie prościej: `apt install
heimdall-flash usb-modeswitch putty-tools`.

## ZLOM

```sh
android tools                  # co jest, czego brakuje, jak zainstalować
android devices                # adb + fastboot + USB (tryby flash)
android install app.apk
android shell / logcat / reboot bootloader / push / pull
android switch -v 12d1 -p 14fe -J   # usb_modeswitch
flash devices                  # fastboot + heimdall detect
flash info                     # fastboot getvar all (odczyt)
flash boot boot.img --dry-run
flash boot boot.img --confirm <serial>
flash heimdall BOOT boot.img --confirm <serial>
flash heimdall pit             # print-pit (odczyt)
serial list
serial open /dev/ttyUSB0 115200
serial plink host              # SSH
serial plink --serial /dev/ttyACM0 115200
```

## COLA (buduje APK, więc też android-tools)

```sh
cola apk build|check           # cargo-apk jak dotychczas
cola apk install [-s SERIAL] [--dry-run] [PLIK.apk]
cola apk run [-s SERIAL] [--activity pakiet/.MainActivity] [--dry-run]
cola android tools|devices|install|shell|logcat|reboot|push|pull
cola flash devices|info|PARTYCJA OBRAZ [--confirm SERIAL] [--dry-run]
cola flash heimdall PARTYCJA OBRAZ|pit
cola serial list|open [PORT] [BAUD]|plink HOST|--serial PORT [BAUD]
cola usb [switch -v VID -p PID ...]
```

`cola apk install` bez pliku buduje APK cargo-apk i instaluje
przez `adb install -r`; `cola apk run` dokłada
`adb shell am start -n <aktywność>` (aktywność z `--activity`,
AndroidManifest.xml albo `[package.metadata.android] package`).

## Bezpieczeństwo flashowania

- Tylko własne urządzenie. Flash wymaga `--confirm <serial>`
  zgodnego z wykrytym serialem albo wpisania seriala
  interaktywnie; `--dry-run` pokazuje komendę i SHA-256 obrazu
  i nic nie flashuje.
- Partycje tylko z allowlisty (boot, init_boot, recovery,
  vendor_boot, dtbo, vbmeta*, system, vendor, product, odm,
  super, userdata, cache, modem, abl/xbl/tz/hyp/keymaster/devcfg
  i odpowiedniki Samsunga wielkimi literami; sufiksy `_a`/`_b`).
- Odrzucane zawsze: `oem unlock`, `flashing unlock/lock`,
  FRP, `erase`, `format`, wipe, `disable-verity/verification`,
  zmiana slotu, partycje logiczne, firehose/EDL. Bez bypassów
  blokad; EDL 9008 jest tylko wykrywany w `android devices`.
- Obraz musi istnieć i być niepusty; przed flashem wypisywany
  jest rozmiar, rodzaj (boot image/AVB/dtbo/zip) i SHA-256.
