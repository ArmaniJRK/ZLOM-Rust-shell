#!/bin/sh
set -e
mkdir -p "$HOME/.rdza/bin"
cp build/usb_modeswitch "$HOME/.rdza/bin/usb_modeswitch"
echo "usb_modeswitch -> $HOME/.rdza/bin/usb_modeswitch"
