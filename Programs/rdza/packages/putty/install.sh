#!/bin/sh
set -e
mkdir -p "$HOME/.rdza/bin"
cp build/plink "$HOME/.rdza/bin/plink"
echo "plink -> $HOME/.rdza/bin/plink"
