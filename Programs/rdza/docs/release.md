# Podpisywanie wydań i kanały aktualizacji

`rdza release sign <PLIK> --version X [--name N]
[--channel stable|beta|nightly] (--key-file K | --unsigned)
[-o MANIFEST]` pisze manifest `.rdza` (blok `release`): nazwa,
wersja, kanał, plik, rozmiar, SHA-256, podpis, czas. Podpisywany
jest kanoniczny payload z metadanymi i SHA-256, więc podmiana
wersji/kanału w manifeście łamie podpis. Klucz `.pem` = Ed25519
przez openssl, inny plik klucza (min. 16 bajtów) = HMAC-SHA256.
Wersja prerelease nie może iść do kanału stable.

`rdza release verify <MANIFEST> [--key-file K]
[--require-signature] [--dir KATALOG]` sprawdza rozmiar i SHA-256
artefaktu (względem katalogu manifestu) oraz podpis, gdy podano
klucz (`.pem` = klucz publiczny Ed25519). Podpis bez klucza jest
raportowany jako niezweryfikowany, nie jako OK.

`rdza release check <MANIFEST> [--channel K] [--current X]`:
kanał użytkownika stable widzi tylko stable, beta widzi
beta+stable, nightly wszystkie. Manifest może mieć wiele bloków
`release` (indeks kanału); wybierana jest najwyższa dopuszczona
wersja nowsza od bieżącej (domyślnie wersja rdza). Wyjście:
`status=update-available|up-to-date|not-in-channel ...`.

Uczciwie: bez sieci i bez auto-aktualizacji binarki — manifest to
lokalny plik (pobranie np. ze SWAPSRV: `rdza module install` albo
`swapsrv get`), check tylko raportuje dostępność.
