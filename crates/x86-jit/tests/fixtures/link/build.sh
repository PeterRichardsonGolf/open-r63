#!/bin/sh
# Rebuilds the linker fixtures (our own code, committed as binaries so tests need no MinGW).
set -eu
cd "$(dirname "$0")"
CC=i686-w64-mingw32-gcc
FLAGS="-O1 -nostdlib -shared -e _DllMain@12 -Wl,--image-base,0x10000000 -Wl,--dynamicbase -Wl,--no-insert-timestamp"
i686-w64-mingw32-dlltool -d host.def -l libhost.a -D host.dll
$CC $FLAGS -o b.dll b.c -Wl,--out-implib,libb.a
$CC $FLAGS -DNO_GHOST -o b_v1.dll b.c
$CC $FLAGS -o a.dll a.c libb.a libhost.a
# fwd.dll: forwarder-only exports; c.dll imports through it.
# no code means no relocation table, so give it its own base
$CC $FLAGS -Wl,--image-base,0x10400000 -o fwd.dll fwd.c fwd.def -Wl,--out-implib,libfwd.a
$CC $FLAGS -o c.dll c.c libfwd.a
rm -f libb.a libhost.a libfwd.a
