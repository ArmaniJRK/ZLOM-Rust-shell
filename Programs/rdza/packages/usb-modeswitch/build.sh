#!/bin/sh
set -e
mkdir -p build
cd build
[ -f usb-modeswitch.tar.bz2 ] || wget https://www.draisberghof.de/usb_modeswitch/usb-modeswitch-2.6.1.tar.bz2 -O usb-modeswitch.tar.bz2
tar xjf usb-modeswitch.tar.bz2 --strip-components=1
make
