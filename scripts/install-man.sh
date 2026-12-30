#!/bin/sh
# Instaluje strony man programów ZLOM. Cel: $1 albo ~/.local/share/man/man1
# (Termux: $PREFIX/share/man/man1). Po instalacji: man zlom, man py2rust.
set -eu
cd "$(dirname "$0")/.."
if [ $# -ge 1 ]; then DEST="$1"
elif [ -n "${PREFIX:-}" ]; then DEST="$PREFIX/share/man/man1"
else DEST="$HOME/.local/share/man/man1"; fi
mkdir -p "$DEST"
cp man/*.1 "$DEST"/
echo "zainstalowano $(ls man/*.1 | wc -l) stron man do $DEST"
case ":${MANPATH:-}:" in
  *":$(dirname "$DEST"):"*) ;;
  *) echo "dodaj do MANPATH: export MANPATH=\"$(dirname "$DEST"):\$MANPATH\"" ;;
esac
