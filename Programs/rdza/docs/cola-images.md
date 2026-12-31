# Obrazy dyskowe COLA: cola img / cola iso

COLA buduje obrazy `.img` i `.iso` z katalogu, weryfikuje je
i pokazuje informacje. Zawartość obrazu instaluje RDZA:
`rdza install ./plik.img` albo `rdza install ./plik.iso`
(instaluje pliki jako pakiet, nie zapisuje obrazu na urządzenie;
do flashowania własnego urządzenia służy `cola flash`).

## cola img

    cola img build KATALOG -o PLIK.img [--fs fat|fat16|fat32|ext4]
                   [--size 64M] [--label NAZWA] [--partitioned]
                   [--bootable] [--bootloader PLIK] [--force]
                   [--no-checksum]
    cola img verify PLIK.img [--sha256 SUMA] [--no-checksum]
    cola img info PLIK.img

- FAT16/FAT32 powstają natywnie w Rust (VFAT, długie nazwy),
  bez narzędzi zewnętrznych. `--fs fat` wybiera FAT16, a dla
  treści powyżej 256 MiB FAT32. Rozmiar domyślny dobierany jest
  do treści (minimum 16 MiB, FAT32 64 MiB), `--size` przyjmuje
  np. `64M`, `1G` (całe MiB).
- ext4 deleguje do `mke2fs -d` z e2fsprogs (Termux:
  `pkg install e2fsprogs`, Debian: `apt install e2fsprogs`,
  albo zmienna `COLA_MKE2FS`). Brak narzędzia to jasny błąd.
- `--partitioned` dokłada tabelę MBR, partycja od 1 MiB
  (typ 0x06 FAT16, 0x0C FAT32, 0x83 ext4).
- `--bootable` z `--partitioned` oznacza partycję aktywną
  i wgrywa kod MBR; bez `--partitioned` wgrywa kod sektora
  startowego systemu plików. `--bootloader PLIK` to własny kod
  (MBR maks. 446 B, FAT maks. 420 B, ext4 maks. 1024 B);
  bez niego wgrywany jest wbudowany stub wypisujący komunikat
  przez BIOS. Sam stub nie ładuje systemu operacyjnego.
- Symlinki i pliki specjalne w katalogu źródłowym są odrzucane.

## cola iso

    cola iso build KATALOG -o PLIK.iso [--label NAZWA] [--bootable]
                   [--boot-image PLIK] [--efi-image PLIK] [--force]
                   [--no-checksum]
    cola iso verify PLIK.iso [--sha256 SUMA] [--no-checksum]
    cola iso info PLIK.iso

ISO9660 + Joliet powstaje natywnie w Rust (nazwy 8.3 w drzewie
głównym, oryginalne nazwy w Joliet). `--bootable` dodaje
El Torito: `--boot-image` to obraz BIOS (np. isolinux.bin,
emulacja dyskietki wykrywana po rozmiarze), `--efi-image` to
obraz UEFI. Ścieżka może wskazywać plik w katalogu źródłowym
albo zewnętrzny (dokładany do korzenia jako BOOT.IMG/EFIBOOT.IMG).
Bez opcji COLA wykrywa `isolinux/isolinux.bin` i
`EFI/BOOT/BOOTX64.EFI` w drzewie; gdy nic nie znajdzie,
`--bootable` kończy się błędem z podpowiedzią.

## Sumy kontrolne i weryfikacja

`build` pisze `PLIK.sha256` obok obrazu (chyba że
`--no-checksum`) i wypisuje SHA-256. `verify` sprawdza strukturę
(FAT: łańcuchy i katalogi, ISO: deskryptory, katalogi i extenty,
ext4: superblok) oraz sumę z `--sha256` albo z pliku `.sha256`.
`info` wypisuje format, rozmiar, etykietę, bootowalność i SHA-256.

## Instalacja przez RDZA

`rdza install ./plik.img|./plik.iso` rozpakowuje zawartość
(FAT i ISO natywnie, ext4 przez `debugfs` z e2fsprogs) z walidacją
ścieżek i limitów, jak inne archiwa. Obraz z manifestem
`rdza.rdza` w korzeniu instaluje się pod nazwą i wersją
z manifestu, bez manifestu powstaje manifest syntetyczny.
