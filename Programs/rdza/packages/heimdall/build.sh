#!/bin/sh
set -e
[ -d src ] || git clone --depth 1 https://github.com/Benjamin-Dobell/Heimdall.git src
cmake -S src -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build -j2
