#!/usr/bin/env bash
# package.sh linux-x64|windows-x64 TAG BUILD_DIR OUT_DIR
#
# Checks the two programs of a release, the engine (rs3) and the launcher (open-r63), and packs them:
# OUT_DIR/open-r63-TAG-linux-x64.tar.gz or OUT_DIR/open-r63-TAG-windows-x64.zip, with one folder of
# the same name inside. Build them first, with SDL3 linked in; BUILD_DIR is where cargo puts them:
#
#   cargo build --release --locked -p rs3-tools -p rs3-launcher --features steam-controller-bundled \
#     [--target x86_64-pc-windows-gnu]
#
# It fails when TAG is not `v` + the version in crates/rs3-tools/Cargo.toml, when a program needs
# a library the player may not have, or when a licence text is missing. The Linux programs
# may need glibc 2.35 at most; RS3_MAX_GLIBC raises that for a trial build on a newer system (do
# not publish one). RS3_REHEARSAL=1 lets the programs of a rehearsal through (docs/releasing.md), which are never
# published either. Needs objdump, cargo, rustc and python3.
#
# The compiler puts parts of its own runtime libraries into the program, so their notices go into
# the archive. They are read where Debian and Ubuntu keep them. On another system, name the files:
#   GCC_NOTICES       GCC's copyright file, with the GCC Runtime Library Exception
#   LIBC_NOTICES      (Linux) glibc's copyright file
#   MINGW_NOTICES     (Windows) mingw-w64's copyright file
#   COMMON_LICENSES   the folder with the licence texts those files point to (GPL-3, LGPL-2.1, ...)
#
# SOURCES.txt in the archive says where the source code of every part is. The versions in it are read
# from git, rustc and the package database. Where one cannot be read, give the text yourself:
#   SOURCE_COMMIT     the full commit of this source code, when it is not a git checkout
#   RUST_SOURCE       the Rust version and where its source is
#   GCC_SOURCE        the source package and version of GCC (of the Windows compiler for Windows)
#   LIBC_SOURCE       (Linux) the source package and version of glibc
#   MINGW_SOURCE      (Windows) the source package and version of mingw-w64
set -euo pipefail

die() {
  echo "package.sh: $*" >&2
  exit 1
}

[ $# -eq 4 ] || die "usage: package.sh linux-x64|windows-x64 TAG BUILD_DIR OUT_DIR"
platform=$1 tag=$2 build=$3 out=$4
root=$(cd "$(dirname "$0")/../.." && pwd)
max_glibc=${RS3_MAX_GLIBC:-2.35}

# glibc's own libraries, the compiler's support library, and ALSA (most desktops have it).
linux_libraries='ld-linux-x86-64.so.2 libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1
  libgcc_s.so.1 libasound.so.2'
# DLLs that every Windows 10 and 11 ships.
windows_libraries='advapi32.dll api-ms-win-core-path-l1-1-0.dll api-ms-win-core-synch-l1-2-0.dll
  api-ms-win-core-winrt-error-l1-1-0.dll bcrypt.dll bcryptprimitives.dll cfgmgr32.dll combase.dll
  comctl32.dll dwmapi.dll dwrite.dll dxgi.dll gdi32.dll imm32.dll kernel32.dll mmdevapi.dll
  msvcrt.dll netapi32.dll ntdll.dll ole32.dll oleaut32.dll opengl32.dll propsys.dll rpcrt4.dll
  secur32.dll setupapi.dll shell32.dll shlwapi.dll uiautomationcore.dll user32.dll userenv.dll uxtheme.dll version.dll
  winmm.dll ws2_32.dll'
# Calls that came with a later Windows 10.
late_calls='IsWow64Process2 VirtualAlloc2 MapViewOfFile3 SetThreadDescription GetThreadDescription
  GetDpiForWindow GetDpiForSystem SetProcessDpiAwarenessContext SetThreadDpiAwarenessContext'

case $platform in
linux-x64) target=x86_64-unknown-linux-gnu format=elf64-x86-64 allowed=$linux_libraries exe= ;;
windows-x64) target=x86_64-pc-windows-gnu format=pei-x86-64 allowed=$windows_libraries exe=.exe ;;
*) die "unknown platform '$platform' (linux-x64 or windows-x64)" ;;
esac
"$root/tools/release/version.sh" "$tag" >/dev/null
programs=("rs3$exe" "open-r63$exe")

check() {
  local binary=$1 headers libraries library kind call
  [ -f "$binary" ] || die "no program at $binary"
  headers=$(LC_ALL=C objdump -p "$binary") || die "objdump cannot read $binary"
  grep -Eq "file format $format\$" <<<"$headers" || die "$binary is not in the $format format"
  if [ "$platform" = linux-x64 ]; then
    libraries=$(awk '$1 == "NEEDED" { print $2 }' <<<"$headers")
    if grep -Eq '^ *(RPATH|RUNPATH) ' <<<"$headers"; then
      die "$binary has a library search path (rpath) from the build machine"
    fi
    "$root/tools/check-glibc.sh" "$binary" "$max_glibc"
    # SDL built without the libudev headers compiles, but never sees the Steam Controller.
    grep -aq 'libudev\.so\.1' "$binary" || die "$binary has no Steam Controller support (SDL3 built without libudev-dev?)"
  else
    libraries=$(sed -n 's/^[[:space:]]*DLL Name: //p' <<<"$headers" | tr '[:upper:]' '[:lower:]')
    # A name that only SDL's own code has.
    grep -aq SDL_JOYSTICK_HIDAPI_GAMECUBE "$binary" || die "$binary was built without SDL3"
    # Windows does not start a program with an import it lacks: calls newer than the first Windows 10 are looked up.
    for call in $late_calls; do
      if grep -Eq "[[:space:]]$call\$" <<<"$headers"; then die "$binary imports $call, which older versions of Windows 10 lack"; fi
    done
    # The launcher must not open a terminal window, and the messages of rs3 belong in one.
    kind=$(awk '$1 == "Subsystem" { print $2 + 0 }' <<<"$headers")
    case $binary in
    */open-r63.exe) [ "$kind" = 2 ] || die "$binary is not a window program" ;;
    *) [ "$kind" = 3 ] || die "$binary is not a terminal program" ;;
    esac
  fi
  [ -n "$libraries" ] || die "$binary lists no libraries"
  for library in $libraries; do
    grep -Fqxi "$library" <<<"$(tr -s '[:space:]' '\n' <<<"$allowed")" ||
      die "$binary needs $library, which players may not have"
  done
  echo "libraries of ${binary##*/}: $(sort -u <<<"$libraries" | tr '\n' ' ')"
}
for program in "${programs[@]}"; do
  check "$build/$program"
  # Only a build with debug assertions knows this name. It can be sent to another server for its updates.
  if grep -aq OPEN_R63_TEST_SERVER "$build/$program"; then
    [ "${RS3_REHEARSAL:-}" = 1 ] || die "$build/$program is a rehearsal build (debug assertions are on)"
    echo "package.sh: warning: $program is a rehearsal build, not for publishing" >&2
  fi
done
if [ "$platform" = linux-x64 ] && [ "$max_glibc" != 2.35 ]; then
  echo "package.sh: warning: the glibc limit is $max_glibc, not 2.35: a trial build, not for publishing" >&2
fi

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
put crates/rs3-launcher/fonts/LICENSE LICENSE-fonts.txt
for program in "${programs[@]}"; do install -m 755 "$build/$program" "$work/$name/$program"; done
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
  sed "s/@TAG@/$tag/g" "$root/tools/release/README-linux.txt" >"$work/$name/README.txt"
  chmod 644 "$work/$name/README.txt"
  put tools/udev/70-rs3-steam-controller.rules 70-rs3-steam-controller.rules
  put tools/release/open-r63.desktop open-r63.desktop
  put tools/release/open-r63.svg open-r63.svg
else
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

# The source packages of the installed files $2..., as "name version" lines; $1 is an override.
# A package can hold code of another one (Ubuntu's Windows compiler is built from the gcc-13
# package): its Built-Using field names that one.
packages_of() {
  local given=$1 file owner found all=
  shift
  if [ -n "$given" ]; then
    printf '%s\n' "$given"
    return
  fi
  for file in "$@"; do
    file=$(realpath -e "$file") && owner=$(dpkg-query -S "$file") || return 1
    found=$(dpkg-query -W -f '${source:Package} ${source:Version}\n${Built-Using}\n' "${owner%%: *}") || return 1
    all+=$found$'\n'
  done
  all=$(tr ',' '\n' <<<"$all" | sed -E 's/\(= *([^)]*)\)/\1/; s/^ +//; s/ +$//; /^$/d' | sort -u)
  grep -Eqv '^[a-z0-9][a-z0-9.+-]* +[0-9][A-Za-z0-9.+:~-]*$' <<<"$all" && return 1
  # Ubuntu keeps every version of its source packages at a fixed address.
  # shellcheck source=/dev/null
  if (. /etc/os-release && [ "$ID" = ubuntu ]) 2>/dev/null; then
    all=$(sed -E 's|^([^ ]+) +(.*)$|\1 \2\n      https://launchpad.net/ubuntu/+source/\1/\2|' <<<"$all")
  fi
  printf '%s\n' "$all"
}
unread() { die "cannot read $1: set $2 (see the top of this script)"; }

commit=${SOURCE_COMMIT:-}
if [ -z "$commit" ] && [ "$(git -C "$root" rev-parse --show-toplevel 2>/dev/null)" -ef "$root" ]; then
  commit=$(git -C "$root" rev-parse HEAD) || commit=
fi
[[ $commit =~ ^[0-9a-f]{40}$ ]] || unread "the commit of this source code" SOURCE_COMMIT

rust=${RUST_SOURCE:-}
if [ -z "$rust" ]; then
  about=$(rustc -vV) || about=
  release=$(sed -n 's/^release: //p' <<<"$about")
  rust_commit=$(sed -n 's/^commit-hash: //p' <<<"$about")
  [[ $release =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $rust_commit =~ ^[0-9a-f]{40}$ ]] || unread "the Rust version" RUST_SOURCE
  # The standard library leaves the commit it was built from in the program.
  for program in "${programs[@]}"; do
    grep -aqF "/rustc/$rust_commit/" "$build/$program" || die "$program was not built with this rustc ($release)"
  done
  rust="Rust $release, commit $rust_commit
      https://github.com/rust-lang/rust/tree/$release
      https://static.rust-lang.org/dist/rustc-$release-src.tar.xz"
fi

if [ "$platform" = linux-x64 ]; then
  gcc=gcc c_library="The GNU C library" c_variable=LIBC_SOURCE c_given=${LIBC_SOURCE:-} c_file=libc_nonshared.a
else
  gcc=x86_64-w64-mingw32-gcc c_library="mingw-w64" c_variable=MINGW_SOURCE c_given=${MINGW_SOURCE:-} c_file=libmingwex.a
fi
gcc_source=$(packages_of "${GCC_SOURCE:-}" "$($gcc -print-file-name=libgcc.a)" "$($gcc -print-file-name=crtbegin.o)") ||
  unread "the source package of GCC" GCC_SOURCE
c_source=$(packages_of "$c_given" "$($gcc -print-file-name=$c_file)") ||
  unread "the source package of $c_library" "$c_variable"
# shellcheck source=/dev/null
system=$(. /etc/os-release 2>/dev/null && echo "${PRETTY_NAME:-}") || system=
indent() { sed 's/^\([^ ]\)/      \1/'; }
{
  cat <<EOF
Source code of Open-R63 $tag ($platform)

1. Open-R63 itself, with the scripts that build and pack it: commit $commit
      https://github.com/PeterRichardsonGolf/open-r63/tree/$commit
   This is the tag $tag. If the two ever differ, the commit is right.

2. The libraries from crates.io (SDL3 is one). The file Cargo.lock in that source code names each
   one with its exact version and checksum. This command, run in the source code, downloads the
   source of all of them (it needs Rust, https://rustup.rs):
      cargo vendor --locked

3. The Rust standard library. It is in the folder "library" of Rust's own source code, and
   the Cargo.lock files there name the libraries it uses.
EOF
  indent <<<"$rust"
  cat <<EOF

4. The small parts of the C compiler and the C library that are linked into every program. These
   are the source packages and versions of the system that built this one${system:+ ($system)}.
   GCC:
EOF
  indent <<<"$gcc_source"
  echo "   $c_library:"
  indent <<<"$c_source"
} >"$work/$name/SOURCES.txt"
if [ "$platform" = windows-x64 ]; then sed -i 's/$/\r/' "$work/$name/SOURCES.txt"; fi
chmod 644 "$work/$name/SOURCES.txt"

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
