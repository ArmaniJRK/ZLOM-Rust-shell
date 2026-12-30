#!/bin/sh
# Instaluje translate i wszystkie programy język2język (py2rust, rust2py, ...)
# do katalogu docelowego (domyślnie ~/.local/bin).
# Użycie: sh scripts/install.sh [katalog-docelowy]
set -eu

dest="${1:-$HOME/.local/bin}"
cd "$(dirname "$0")/.."

cargo build --release
mkdir -p "$dest"

# Jawna lista binarek zamiast globa *2*: podstawiony w target/release
# plik o pasującej nazwie nie zostanie zainstalowany, a symlink
# w katalogu docelowym jest usuwany przed kopiowaniem (cp nie
# nadpisze celu linku). Źródło musi być zwykłym plikiem, nie symlinkiem.
count=0
for bin in translate \
    c2cpp c2kotlin c2node c2py c2ruby c2rust \
    cpp2c cpp2kotlin cpp2node cpp2py cpp2ruby cpp2rust \
    kotlin2c kotlin2cpp kotlin2node kotlin2py kotlin2ruby kotlin2rust \
    node2c node2cpp node2kotlin node2py node2ruby node2rust \
    py2c py2cpp py2kotlin py2node py2ruby py2rust \
    ruby2c ruby2cpp ruby2kotlin ruby2node ruby2py ruby2rust \
    rust2c rust2cpp rust2kotlin rust2node rust2py rust2ruby
do
    src="target/release/$bin"
    [ -f "$src" ] && [ ! -L "$src" ] && [ -x "$src" ] || {
        echo "Brak binarki $src (cargo build --release nie zbudował?)" >&2
        exit 1
    }
    rm -f "$dest/$bin"
    cp "$src" "$dest/$bin"
    chmod 755 "$dest/$bin"
    count=$((count + 1))
done

echo "Zainstalowano $count programów do $dest"
echo "Upewnij się, że $dest jest w PATH."
