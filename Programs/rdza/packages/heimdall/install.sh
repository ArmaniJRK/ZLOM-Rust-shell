#!/bin/sh
set -e
mkdir -p "$HOME/.rdza/bin"
cp build/bin/heimdall "$HOME/.rdza/bin/heimdall" 2>/dev/null || cp build/heimdall "$HOME/.rdza/bin/heimdall"
echo "heimdall -> $HOME/.rdza/bin/heimdall"
