#!/usr/bin/env bash
# package.sh linux-x64|windows-x64 TAG BINARY OUT_DIR
#
# Checks a release binary and packs it: OUT_DIR/open-r63-TAG-linux-x64.tar.gz or
# OUT_DIR/open-r63-TAG-windows-x64.zip, with one folder of the same name inside. Build the binary
# first, with SDL3 linked in:
#
#   cargo build --release --locked -p rs3-tools --features steam-controller-bundled \
#     [--target x86_64-pc-windows-gnu]
#
# It fails when TAG is not `v` + the version in crates/rs3-tools/Cargo.toml, when the binary needs
# a library the player may not have, or when a licence text is missing. The Linux binary
# may need glibc 2.35 at most; RS3_MAX_GLIBC raises that for a trial build on a newer system (do
# not publish one). Needs objdump, cargo, rustc and python3.
#
# The compiler puts parts of its own runtime libraries into the program, so their notices go into
# the archive. They are read where Debian and Ubuntu keep them. On another system, name the files:
#   GCC_NOTICES       GCC's copyright file, with the GCC Runtime Library Exception
#   LIBC_NOTICES      (Linux) glibc's copyright file
#   MINGW_NOTICES     (Windows) mingw-w64's copyright file
#   COMMON_LICENSES   the folder with the licence texts those files point to (GPL-3, LGPL-2.1, ...)
set -euo pipefail

die() {
  echo "package.sh: $*" >&2
  exit 1
}

[ $# -eq 4 ] || die "usage: package.sh linux-x64|windows-x64 TAG BINARY OUT_DIR"
platform=$1 tag=$2 binary=$3 out=$4
root=$(cd "$(dirname "$0")/../.." && pwd)
max_glibc=${RS3_MAX_GLIBC:-2.35}

# glibc's own libraries, the compiler's support library, and ALSA (most desktops have it).
linux_libraries='ld-linux-x86-64.so.2 libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1
  libgcc_s.so.1 libasound.so.2'
# DLLs that every Windows 10 and 11 ships.
windows_libraries='advapi32.dll api-ms-win-core-synch-l1-2-0.dll api-ms-win-core-winrt-error-l1-1-0.dll
  bcrypt.dll bcryptprimitives.dll combase.dll dwmapi.dll dxgi.dll gdi32.dll imm32.dll kernel32.dll
  mmdevapi.dll msvcrt.dll ntdll.dll ole32.dll oleaut32.dll opengl32.dll propsys.dll rpcrt4.dll
  setupapi.dll shell32.dll user32.dll userenv.dll uxtheme.dll version.dll winmm.dll ws2_32.dll'

case $platform in
linux-x64) target=x86_64-unknown-linux-gnu format=elf64-x86-64 allowed=$linux_libraries ;;
windows-x64) target=x86_64-pc-windows-gnu format=pei-x86-64 allowed=$windows_libraries ;;
*) die "unknown platform '$platform' (linux-x64 or windows-x64)" ;;
esac
"$root/tools/release/version.sh" "$tag" >/dev/null
[ -f "$binary" ] || die "no binary at $binary"

headers=$(LC_ALL=C objdump -p "$binary") || die "objdump cannot read $binary"
grep -Eq "file format $format\$" <<<"$headers" || die "$binary is not in the $format format"
if [ "$platform" = linux-x64 ]; then
  libraries=$(awk '$1 == "NEEDED" { print $2 }' <<<"$headers")
  if grep -Eq '^ *(RPATH|RUNPATH) ' <<<"$headers"; then
    die "$binary has a library search path (rpath) from the build machine"
  fi
  "$root/tools/check-glibc.sh" "$binary" "$max_glibc"
  if [ "$max_glibc" != 2.35 ]; then
    echo "package.sh: warning: the glibc limit is $max_glibc, not 2.35: a trial build, not for publishing" >&2
  fi
  # SDL built without the libudev headers compiles, but never sees the Steam Controller.
  grep -aq 'libudev\.so\.1' "$binary" || die "$binary has no Steam Controller support (SDL3 built without libudev-dev?)"
else
  libraries=$(sed -n 's/^[[:space:]]*DLL Name: //p' <<<"$headers" | tr '[:upper:]' '[:lower:]')
fi
[ -n "$libraries" ] || die "$binary lists no libraries"
for library in $libraries; do
  grep -Fqxi "$library" <<<"$(tr -s '[:space:]' '\n' <<<"$allowed")" ||
    die "$binary needs $library, which players may not have"
done
echo "libraries: $(sort -u <<<"$libraries" | tr '\n' ' ')"

name=open-r63-$tag-$platform
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/$name/mods" "$out"
out=$(cd "$out" && pwd)

put() { install -m 644 "$root/$1" "$work/$name/$2"; }
# Windows line endings: cmd.exe can miss a label in a batch file without them.
put_crlf() { sed "s/@TAG@/$tag/g; s/\r*\$/\r/" "$root/$1" >"$work/$name/$2" && chmod 644 "$work/$name/$2"; }

put LICENSE LICENSE
put CREDITS.md CREDITS.md
for f in SmartTarget.u SmartTarget.int ECTFix.u; do
  put "data/prebuilt/$f" "mods/$f"
done
# SDL also has notices inside its source files: one text of ours per SDL version.
sdl=$(awk '/^name = "sdl3-src"$/ { getline; gsub(/[^0-9.]/, ""); print }' "$root/Cargo.lock")
sdl_notices=$root/tools/release/licenses/sdl3-src-$sdl-notices.txt
[ -f "$sdl_notices" ] || die "no $sdl_notices: read the notices in the source files of the new SDL and write it"
notices=(--extra "Notices inside SDL's source files=$sdl_notices"
  --rust-notices "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html")
if [ "$platform" = linux-x64 ]; then
  install -m 755 "$binary" "$work/$name/rs3"
  sed "s/@TAG@/$tag/g" "$root/tools/release/README-linux.txt" >"$work/$name/README.txt"
  chmod 644 "$work/$name/README.txt"
  put tools/udev/70-rs3-steam-controller.rules 70-rs3-steam-controller.rules
else
  install -m 755 "$binary" "$work/$name/rs3.exe"
  put_crlf tools/release/README-windows.txt README.txt
  put_crlf tools/windows/play.bat play.bat
fi

# What the link maps show: from GCC, crtbegin, crtend and members of libgcc and libgcc_eh; from
# mingw-w64, the start-up code, libmingw32, libmingwex, libmsvcrt and the DLL import libraries;
# from glibc, the start-up code and libc_nonshared. Not libstdc++, and not winpthreads.
if [ "$platform" = linux-x64 ]; then
  gcc_notices=${GCC_NOTICES:-/usr/share/doc/gcc-$(gcc -dumpversion | cut -d. -f1)-base/copyright}
  libc_title="The GNU C library's start-up code" libc_notices=${LIBC_NOTICES:-/usr/share/doc/libc6-dev/copyright}
else
  gcc_notices=${GCC_NOTICES:-/usr/share/doc/gcc-mingw-w64-base/copyright}
  libc_title="The mingw-w64 runtime" libc_notices=${MINGW_NOTICES:-/usr/share/doc/mingw-w64-x86-64-dev/copyright}
fi
for f in "$gcc_notices" "$libc_notices"; do
  [ -s "$f" ] || die "no notices at $f (see the top of this script for the variables that name them)"
done
grep -q 'GCC RUNTIME LIBRARY EXCEPTION' "$gcc_notices" || die "$gcc_notices lacks the GCC Runtime Library Exception"
notices+=(--extra "GCC's runtime library=$gcc_notices" --extra "$libc_title=$libc_notices")
# Those files point to licence texts that only a Debian system has: add each one.
common=${COMMON_LICENSES:-/usr/share/common-licenses}
texts=$(grep -oh '/usr/share/common-licenses/[A-Za-z0-9.-]*[A-Za-z0-9]' "$gcc_notices" "$libc_notices" | sed 's|.*/||' | sort -u) || texts=
for text in $texts; do
  [ -s "$common/$text" ] || die "no licence text $common/$text, which the notices of the runtime libraries point to"
  notices+=(--extra "/usr/share/common-licenses/$text=$common/$text")
done
python3 "$root/tools/third-party-licenses.py" --target "$target" --features steam-controller-bundled \
  --out "$work/$name/THIRD-PARTY-LICENSES.txt" "${notices[@]}"
chmod 644 "$work/$name/THIRD-PARTY-LICENSES.txt"

# The same input gives the same archive: one date (the commit's), a fixed order, no user names.
epoch=${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct 2>/dev/null || date +%s)}
export TZ=UTC LC_ALL=C
find "$work/$name" -exec touch -d "@$epoch" {} +
cd "$work"
if [ "$platform" = linux-x64 ]; then
  archive=$name.tar.gz
  tar --sort=name --owner=0 --group=0 --numeric-owner --mode=go=rX -cf - "$name" | gzip -9n >"$archive"
else
  archive=$name.zip
  python3 - "$name" "$archive" <<'PY'
import os, sys, zipfile
name, archive = sys.argv[1:]
paths = sorted(os.path.join(at, f) for at, _, files in os.walk(name) for f in files)
with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for path in paths:
        z.write(path)
PY
fi
mv -f "$archive" "$out/$archive"
echo "packed: $out/$archive ($(stat -c %s "$out/$archive") bytes)"
