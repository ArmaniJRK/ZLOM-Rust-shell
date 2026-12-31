#!/bin/sh
set -e
[ -d src ] || git clone --depth 1 https://git.tartarus.org/simon/putty.git src
cmake -S src -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build --target plink -j2
