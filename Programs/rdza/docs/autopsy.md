# Autopsy — analiza plików i pakietów

Moduł analizy w stylu kryminalistycznym w RDZA. Tylko odczyt,
rdzeń Rust, bez zewnętrznych zależności modułu.

## Komendy

    rdza autopsy analyze <plik|katalog> [--json]
    rdza autopsy timeline <katalog>
    rdza autopsy hash <plik>

## Co raportuje

- typ pliku po magic bytes (ELF, PE, ZIP/APK, gzip, bzip2, xz,
  zstd, 7z, RAR, ar/.deb, PNG, JPEG, PDF, skrypt, tar, tekst)
- SHA-256, rozmiar, czas modyfikacji
- entropia Shannona 0–8, uwaga przy >7.5 (możliwe pakowanie)
- liczba stringów >=6 znaków i próbka
- nagłówki ELF (klasa, endian, architektura) i PE (offset sygnatury)
- zawartość archiwów tar, zip/APK (katalog centralny) i ar/.deb
- dla katalogu: raport każdego pliku i grupy duplikatów po SHA-256
- timeline: pliki katalogu posortowane po czasie modyfikacji

Limity: brak analizy obrazów dysków i odzyskiwania usuniętych
plików, archiwa skompresowane (tar.gz) bez listowania wnętrza.
