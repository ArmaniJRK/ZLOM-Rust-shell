# Meth — analiza metadata ELF/PE/APK

Wąski moduł metadata w RDZA: nagłówki, sekcje z rozmiarami
i entropią, stringi, importy/biblioteki tam, gdzie da się je
sparsować. Tylko metadata i odczyt, bez sygnatur payloadów.

    rdza meth analyze <plik> [--json]

ELF: sekcje z nazwami z shstrtab, entropia per sekcja, biblioteki
.so ze stringów. PE: sekcje z tabeli sekcji. APK/ZIP: wpisy
katalogu centralnego z rozmiarami skompresowanymi.
