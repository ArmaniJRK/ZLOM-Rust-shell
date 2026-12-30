#!/bin/sh
# Instaluje translate i wszystkie programy język2język (py2rust, rust2py, ...)
# do katalogu docelowego (domyślnie ~/.local/bin).
# Użycie: sh scripts/install.sh [katalog-docelowy]
set -eu

dest="${1:-$HOME/.local/bin}"
cd "$(dirname "$0")/.."

cargo build --release
mkdir -p "$dest"

count=0
for bin in target/release/translate target/release/*2*; do
    case "$bin" in
        *.d) continue ;;
    esac
    [ -f "$bin" ] && [ -x "$bin" ] || continue
    cp "$bin" "$dest/"
    count=$((count + 1))
done

echo "Zainstalowano $count programów do $dest"
echo "Upewnij się, że $dest jest w PATH."
