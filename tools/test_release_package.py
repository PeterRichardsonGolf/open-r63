#!/usr/bin/env python3
"""Tests for tools/release/version.sh and package.sh on a synthetic repo, with stand-ins for
objdump, rustc and the licence collector."""

import os
import shutil
import stat
import subprocess
import tarfile
import tempfile
import unittest
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))

LINUX = """
prog:     file format elf64-x86-64

Dynamic Section:
  NEEDED               libasound.so.2
  NEEDED               libc.so.6
"""
WINDOWS = """
prog:     file format pei-x86-64

Subsystem\t\t00000003\t(Windows CUI)
\tDLL Name: KERNEL32.dll
\tDLL Name: msvcrt.dll
"""
WINDOW = WINDOWS.replace("00000003\t(Windows CUI)", "00000002\t(Windows GUI)")
# `objdump -p` prints $OBJDUMP_P, or $OBJDUMP_WINDOW for the launcher when set; `objdump -T` prints one symbol of glibc $OBJDUMP_GLIBC.
OBJDUMP = """#!/bin/sh
case $1 in
-p)
  case $2 in
  */open-r63*) printf '%s\\n' "${OBJDUMP_WINDOW:-$OBJDUMP_P}" ;;
  *) printf '%s\\n' "$OBJDUMP_P" ;;
  esac ;;
-T)
  [ -z "$OBJDUMP_FAILS" ] || exit 9
  [ -z "$OBJDUMP_NO_GLIBC" ] || exit 0
  echo "0000 DF *UND* 0000 (GLIBC_${OBJDUMP_GLIBC:-2.34}) some_call"
  ;;
esac
"""
RUST_COMMIT = "a1" * 20
SDL = "SDL_JOYSTICK_HIDAPI_GAMECUBE"
SOURCE_COMMIT = "b2" * 20
RUSTC = f"""#!/bin/sh
[ "$1" != -vV ] || {{ printf 'release: %s\\ncommit-hash: {RUST_COMMIT}\\n' "${{RUSTC_RELEASE-1.99.3}}"; exit; }}
echo /toolchain
"""
GCC = """#!/bin/sh
case $1 in
-dumpversion) echo 11.4.0 ;;
-print-file-name=*) echo "@DIR@/${1#*=}" ;;
esac
"""
# Each file belongs to a package named after it; $DPKG_FAILS names a file that no package owns.
DPKG_QUERY = """#!/bin/sh
for last; do :; done
case $1 in
-S)
  case $last in *"${DPKG_FAILS:-nothing}") exit 1 ;; esac
  case $last in
  */windows/libmingwex.a) echo "mingw-dev: $last" ;;
  */windows/*) echo "wincc: $last" ;;
  */libc_nonshared.a) echo "libc-dev:amd64: $last" ;;
  *) echo "libgcc-dev:amd64: $last" ;;
  esac ;;
-W)
  case $last in
  mingw-dev) printf 'mingw-w64 11.0.1-3build1\\n\\n' ;;
  wincc) printf 'gcc-mingw-w64 26.1\\ngcc-13 (= 13.2.0-6ubuntu1)\\n' ;;
  libc-dev:amd64) printf 'glibc 2.35-0ubuntu3.8\\n\\n' ;;
  libgcc-dev:amd64) printf 'gcc-11 11.4.0-1ubuntu1~22.04\\n\\n' ;;
  esac ;;
esac
"""
COLLECTOR = """import sys
a = sys.argv[1:]
at = a.index("--out")
with open(a[at + 1], "w") as f:
    f.write("licences: " + " ".join(a[:at] + a[at + 2:]) + "\\n")
"""


class ReleasePackage(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="release-package-")
        self.addCleanup(shutil.rmtree, self.root)
        self.repo = os.path.join(self.root, "repo")
        self.out = os.path.join(self.root, "out dir")
        for rel in ("tools/release/package.sh", "tools/release/version.sh", "tools/check-glibc.sh"):
            with open(os.path.join(HERE, "..", rel), encoding="utf-8") as f:
                self.write(f"repo/{rel}", f.read(), 0o755)
        self.version("0.2.0-pre.1")
        for rel in (
            "LICENSE", "CREDITS.md", "data/prebuilt/SmartTarget.u", "data/prebuilt/SmartTarget.int",
            "data/prebuilt/ECTFix.u", "data/prebuilt/sources.digest", "tools/udev/70-rs3-steam-controller.rules",
            "tools/release/README-linux.txt", "tools/release/README-windows.txt", "tools/windows/play.bat",
            "tools/release/open-r63.desktop", "tools/release/open-r63.svg", "crates/rs3-launcher/fonts/LICENSE",
        ):
            self.write(f"repo/{rel}", f"{rel}\n@TAG@\n")
        self.write("repo/Cargo.lock", '[[package]]\nname = "sdl3-src"\nversion = "3.4.20"\nsource = "x"\n')
        self.write("repo/tools/release/licenses/sdl3-src-3.4.20-notices.txt", "notices\n")
        self.write("repo/tools/third-party-licenses.py", COLLECTOR)
        self.write("bin/objdump", OBJDUMP, 0o755)
        for name, gcc in (("bin/gcc", "linux"), ("bin/x86_64-w64-mingw32-gcc", "windows")):
            self.write(name, GCC.replace("@DIR@", os.path.join(self.root, "lib", gcc)), 0o755)
            for f in ("libgcc.a", "crtbegin.o", "libc_nonshared.a", "libmingwex.a"):
                self.write(f"lib/{gcc}/{f}", "x")
        self.write("bin/dpkg-query", DPKG_QUERY, 0o755)
        # The notices of the runtime libraries, and the licence texts they point to.
        licences = "/usr/share/common-licenses/"
        self.notices = {
            "GCC_NOTICES": self.write("doc/gcc", f"GCC RUNTIME LIBRARY EXCEPTION\nin `{licences}GPL-3'.\n"),
            "LIBC_NOTICES": self.write("doc/libc", f"in `{licences}LGPL-2.1'.\n"),
            "MINGW_NOTICES": self.write("doc/mingw", f"found in {licences}GPL. See {licences}LGPL-2.1.\n"),
            "COMMON_LICENSES": os.path.join(self.root, "common"),
        }
        for text in ("GPL", "GPL-3", "LGPL-2.1"):
            self.write(f"common/{text}", "text\n")
        self.write("bin/rustc", RUSTC, 0o755)
        self.built = os.path.join(self.root, "built")
        for program in ("rs3", "open-r63"):
            for name in (program, program + ".exe"):
                self.program(name, f"{program} libudev.so.1 {SDL} /rustc/{RUST_COMMIT}/library\n")

    def write(self, rel, text, mode=0o644):
        path = os.path.join(self.root, *rel.split("/"))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(text)
        os.chmod(path, mode)
        return path

    def program(self, name, text):
        return self.write(f"built/{name}", text)

    def version(self, version):
        self.write("repo/crates/rs3-tools/Cargo.toml",
                   f'[package]\nname = "rs3-tools"\nversion = "{version}"\n\n[dependencies.x]\nversion = "9.9.9"\n')

    def run_tool(self, tool, *args, **env):
        base = {k: v for k, v in os.environ.items() if k != "RS3_MAX_GLIBC"}
        env = {**base, "PATH": os.path.join(self.root, "bin") + os.pathsep + os.environ["PATH"],
               "OBJDUMP_P": LINUX, "SOURCE_DATE_EPOCH": "1700000000", "SOURCE_COMMIT": SOURCE_COMMIT, **self.notices, **env}
        p = subprocess.run([os.path.join(self.repo, "tools", "release", tool), *args], env=env,
                           capture_output=True, text=True)
        return p.returncode, p.stdout + p.stderr

    def package(self, platform="linux-x64", tag="v0.2.0-pre.1", **env):
        return self.run_tool("package.sh", platform, tag, self.built, self.out, **env)

    def windows(self, **env):
        return self.package("windows-x64", **{"OBJDUMP_P": WINDOWS, "OBJDUMP_WINDOW": WINDOW, **env})

    def assert_refused(self, result, message):
        code, text = result
        self.assertNotEqual(code, 0, text)
        self.assertIn(message, text)
        self.assertFalse(os.path.isdir(self.out) and os.listdir(self.out), "nothing is packed")

    def test_version_is_the_packages_own(self):
        self.assertEqual(self.run_tool("version.sh"), (0, "0.2.0-pre.1\n"))
        self.assertEqual(self.run_tool("version.sh", "v0.2.0-pre.1"), (0, "0.2.0-pre.1\n"))
        self.version("1.2.3")
        self.assertEqual(self.run_tool("version.sh"), (0, "1.2.3\n"))
        for bad in ("1.2", "1.2.3/../x", "1.2.3 x", "", "1.2.3-rc.1", "1.2.3-pre", "1.2.3-pre.x", "1.2.3-pre.1.2"):
            self.version(bad)
            self.assertEqual(self.run_tool("version.sh")[0], 1, bad)

    def test_a_tag_that_is_not_the_version_is_refused(self):
        for tag in ("v0.2.0", "0.2.0-pre.1", "v0.2.0-pre.10", "v0.2.0-pre.1; id", ""):
            self.assert_refused(self.package(tag=tag), "is not 'v0.2.0-pre.1'")

    def test_linux_archive(self):
        code, text = self.package()
        self.assertEqual(code, 0, text)
        name = "open-r63-v0.2.0-pre.1-linux-x64"
        self.assertEqual(os.listdir(self.out), [name + ".tar.gz"])
        with tarfile.open(os.path.join(self.out, name + ".tar.gz")) as t:
            members = {m.name: m for m in t.getmembers()}
            licences = t.extractfile(f"{name}/THIRD-PARTY-LICENSES.txt").read().decode()
            readme = t.extractfile(f"{name}/README.txt").read().decode()
            sources = t.extractfile(f"{name}/SOURCES.txt").read().decode()
            font = t.extractfile(f"{name}/LICENSE-fonts.txt").read().decode()
            programs = {n: t.extractfile(f"{name}/{n}").read().decode() for n in ("rs3", "open-r63")}
        self.assertEqual(sorted(n for n, m in members.items() if m.isfile()), sorted(f"{name}/{f}" for f in (
            "70-rs3-steam-controller.rules", "CREDITS.md", "LICENSE", "LICENSE-fonts.txt", "README.txt", "SOURCES.txt",
            "THIRD-PARTY-LICENSES.txt", "mods/ECTFix.u", "mods/SmartTarget.int", "mods/SmartTarget.u",
            "open-r63", "open-r63.desktop", "open-r63.svg", "rs3")))
        self.assertEqual({m.name.split("/")[0] for m in members.values()}, {name})
        for m in members.values():
            self.assertEqual((m.uid, m.gid, m.uname, m.gname, m.mtime), (0, 0, "", "", 1700000000), m.name)
            self.assertEqual(bool(m.mode & stat.S_IXUSR), m.isdir() or m.name.endswith(("/rs3", "/open-r63")), m.name)
        self.assertEqual([programs[n].split()[0] for n in ("rs3", "open-r63")], ["rs3", "open-r63"])
        self.assertEqual(font, "crates/rs3-launcher/fonts/LICENSE\n@TAG@\n")
        self.assertEqual(readme, "tools/release/README-linux.txt\nv0.2.0-pre.1\n")
        self.assertIn("--target x86_64-unknown-linux-gnu --features steam-controller-bundled", licences)
        self.assertIn("licenses/sdl3-src-3.4.20-notices.txt", licences)
        self.assertIn("/toolchain/share/doc/rust/COPYRIGHT-library.html", licences)
        self.assertIn("GCC's runtime library=" + self.notices["GCC_NOTICES"], licences)
        self.assertIn("start-up code=" + self.notices["LIBC_NOTICES"], licences)
        self.assertIn("common/GPL-3", licences)
        self.assertIn("common/LGPL-2.1", licences)
        self.assertNotIn("mingw", licences)
        for text in ("Open-R63 v0.2.0-pre.1 (linux-x64)", f"/open-r63/tree/{SOURCE_COMMIT}\n", "cargo vendor --locked",
                     f"Rust 1.99.3, commit {RUST_COMMIT}\n", "/rustc-1.99.3-src.tar.xz\n",
                     "gcc-11 11.4.0-1ubuntu1~22.04\n", "glibc 2.35-0ubuntu3.8\n"):
            self.assertIn(text, sources)
        self.assertNotIn("mingw", sources)

    def test_windows_archive(self):
        code, text = self.windows()
        self.assertEqual(code, 0, text)
        name = "open-r63-v0.2.0-pre.1-windows-x64"
        self.assertEqual(os.listdir(self.out), [name + ".zip"])
        with zipfile.ZipFile(os.path.join(self.out, name + ".zip")) as z:
            files = sorted(n for n in z.namelist() if not n.endswith("/"))
            licences = z.read(f"{name}/THIRD-PARTY-LICENSES.txt").decode()
            bat = z.read(f"{name}/play.bat").decode()
            sources = z.read(f"{name}/SOURCES.txt").decode()
            programs = [z.read(f"{name}/{n}.exe").decode().split()[0] for n in ("rs3", "open-r63")]
        self.assertEqual(programs, ["rs3", "open-r63"])
        self.assertEqual(files, sorted(f"{name}/{f}" for f in (
            "CREDITS.md", "LICENSE", "LICENSE-fonts.txt", "README.txt", "SOURCES.txt", "THIRD-PARTY-LICENSES.txt",
            "mods/ECTFix.u", "mods/SmartTarget.int", "mods/SmartTarget.u", "open-r63.exe", "play.bat", "rs3.exe")))
        self.assertEqual(bat, "tools/windows/play.bat\r\nv0.2.0-pre.1\r\n")
        self.assertIn("--target x86_64-pc-windows-gnu", licences)
        for text in ("gcc-mingw-w64 26.1\r\n", "gcc-13 13.2.0-6ubuntu1\r\n", "mingw-w64 11.0.1-3build1\r\n"):
            self.assertIn(" " + text, sources)
        self.assertNotIn("glibc", sources)
        self.assertIn("The mingw-w64 runtime=" + self.notices["MINGW_NOTICES"], licences)
        self.assertIn("GCC's runtime library=" + self.notices["GCC_NOTICES"], licences)
        for text in ("GPL", "GPL-3", "LGPL-2.1"):
            self.assertIn(f"/usr/share/common-licenses/{text}={self.root}/common/{text}", licences)

    def test_the_same_input_gives_the_same_archive(self):
        def packed():
            self.assertEqual(self.package()[0], 0)
            path = os.path.join(self.out, "open-r63-v0.2.0-pre.1-linux-x64.tar.gz")
            with open(path, "rb") as f:
                return f.read()
        self.assertEqual(packed(), packed())

    def test_a_library_the_player_may_not_have_is_refused(self):
        self.assert_refused(self.package(OBJDUMP_P=LINUX + "  NEEDED               libSDL3.so.0\n"), "needs libSDL3.so.0")
        self.assert_refused(self.windows(OBJDUMP_P=WINDOWS + "\tDLL Name: libwinpthread-1.dll\n"),
                            "rs3.exe needs libwinpthread-1.dll")
        self.assert_refused(self.windows(OBJDUMP_WINDOW=WINDOW + "\tDLL Name: libwinpthread-1.dll\n"),
                            "open-r63.exe needs libwinpthread-1.dll")
        self.assert_refused(self.package(OBJDUMP_WINDOW=LINUX + "  NEEDED               libfontconfig.so.1\n"),
                            "open-r63 needs libfontconfig.so.1")
        self.assert_refused(self.package(OBJDUMP_P=LINUX + "  RUNPATH              /build/lib\n"), "search path")
        self.assert_refused(self.package(OBJDUMP_P="prog:     file format elf64-x86-64\n"), "lists no libraries")

    def test_a_call_that_an_older_windows_lacks_is_refused(self):
        late = "\t6f8d2c\t  905  IsWow64Process2\n"
        self.assert_refused(self.windows(OBJDUMP_P=WINDOWS + late), "rs3.exe imports IsWow64Process2")
        self.assert_refused(self.windows(OBJDUMP_WINDOW=WINDOW + late), "open-r63.exe imports IsWow64Process2")

    def test_the_glibc_limit(self):
        self.assert_refused(self.package(OBJDUMP_GLIBC="2.36"), "needs glibc newer than 2.35")
        code, text = self.package(OBJDUMP_GLIBC="2.36", RS3_MAX_GLIBC="2.36")
        self.assertEqual(code, 0, text)
        self.assertIn("not for publishing", text)

    def test_an_unreadable_glibc_version_is_refused(self):
        self.assert_refused(self.package(OBJDUMP_FAILS="1"), "objdump cannot read the symbols")
        self.assert_refused(self.package(OBJDUMP_NO_GLIBC="1"), "names no glibc version")

    def test_a_missing_runtime_notice_is_refused(self):
        windows = self.windows
        for refused, name in ((self.package, "GCC_NOTICES"), (self.package, "LIBC_NOTICES"),
                              (windows, "GCC_NOTICES"), (windows, "MINGW_NOTICES")):
            self.assert_refused(refused(**{name: "/nowhere/copyright"}), "no notices at /nowhere/copyright")
            self.assert_refused(refused(COMMON_LICENSES="/nowhere"), "no licence text /nowhere/GPL")
        plain = self.write("doc/plain", "GPL only\n")
        self.assert_refused(self.package(GCC_NOTICES=plain), "lacks the GCC Runtime Library Exception")

    def test_a_source_that_cannot_be_read_is_refused(self):
        windows = self.windows
        for refused, env, variable in (
            (self.package, {"SOURCE_COMMIT": ""}, "SOURCE_COMMIT"), (self.package, {"SOURCE_COMMIT": "main"}, "SOURCE_COMMIT"),
            (self.package, {"RUSTC_RELEASE": ""}, "RUST_SOURCE"), (self.package, {"DPKG_FAILS": "libgcc.a"}, "GCC_SOURCE"),
            (self.package, {"DPKG_FAILS": "libc_nonshared.a"}, "LIBC_SOURCE"), (windows, {"DPKG_FAILS": "crtbegin.o"}, "GCC_SOURCE"),
            (windows, {"DPKG_FAILS": "libmingwex.a"}, "MINGW_SOURCE"),
        ):
            self.assert_refused(refused(**env), f"set {variable} ")
        self.program("open-r63", "program libudev.so.1 /rustc/another/library\n")
        self.assert_refused(self.package(), "open-r63 was not built with this rustc (1.99.3)")

    def test_sources_named_by_hand(self):
        code, text = self.package(RUSTC_RELEASE="", DPKG_FAILS=".a", RUST_SOURCE="Rust from elsewhere",
                                  GCC_SOURCE="gcc 16.2.0 (other)", LIBC_SOURCE="glibc 2.43 (other)")
        self.assertEqual(code, 0, text)
        name = "open-r63-v0.2.0-pre.1-linux-x64"
        with tarfile.open(os.path.join(self.out, name + ".tar.gz")) as t:
            sources = t.extractfile(f"{name}/SOURCES.txt").read().decode()
        for given in ("Rust from elsewhere", "gcc 16.2.0 (other)", "glibc 2.43 (other)"):
            self.assertIn(f" {given}\n", sources)

    def test_the_commit_comes_from_this_repository_only(self):
        def git(at, *args):
            return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false",
                                   "-c", "core.hooksPath=/dev/null", "-C", at, *args],
                                  check=True, capture_output=True, text=True).stdout.strip()
        git(self.root, "init", "-q")
        git(self.root, "commit", "-q", "--allow-empty", "-m", "parent")
        self.assert_refused(self.package(SOURCE_COMMIT=""), "set SOURCE_COMMIT ")
        git(self.repo, "init", "-q")
        git(self.repo, "commit", "-q", "--allow-empty", "-m", "own")
        self.assertEqual(self.package(SOURCE_COMMIT="")[0], 0)
        name = "open-r63-v0.2.0-pre.1-linux-x64"
        with tarfile.open(os.path.join(self.out, name + ".tar.gz")) as t:
            self.assertIn(git(self.repo, "rev-parse", "HEAD"), t.extractfile(f"{name}/SOURCES.txt").read().decode())

    def test_the_wrong_kind_of_binary_is_refused(self):
        self.assert_refused(self.package(OBJDUMP_P=WINDOWS), "is not in the elf64-x86-64 format")
        self.assert_refused(self.package("windows-x64"), "is not in the pei-x86-64 format")
        self.assert_refused(self.package("macos-x64"), "unknown platform")
        for name in ("open-r63", "rs3"):
            self.program(name, "program without the library name\n")
            self.assert_refused(self.package(), f"{name} has no Steam Controller support")
            self.program(name + ".exe", f"program /rustc/{RUST_COMMIT}/library\n")
            self.assert_refused(self.windows(), f"{name}.exe was built without SDL3")

    def test_the_menu_entry_command_takes_a_folder_with_signs(self):
        with open(os.path.join(HERE, "release", "README-linux.txt"), encoding="utf-8") as f:
            readme = f.read()
        start = readme.index("    mkdir -p")
        command = readme[start:readme.index("\n\n", start)]
        for folder in ("plain", "a & b", "a|b"):
            at = os.path.join(self.root, "menu", folder)
            home = os.path.join(self.root, "home of " + folder)
            os.makedirs(at)
            shutil.copy(os.path.join(HERE, "release", "open-r63.desktop"), at)
            env = {**os.environ, "HOME": home, "PWD": at}
            subprocess.run(["bash", "-c", command], cwd=at, env=env, check=True)
            with open(os.path.join(home, ".local/share/applications/open-r63.desktop"), encoding="utf-8") as f:
                entry = dict(line.split("=", 1) for line in f.read().splitlines() if "=" in line)
            self.assertEqual((entry["Exec"], entry["Icon"]), (f'"{at}/open-r63"', at + "/open-r63.svg"))

    def test_both_programs_are_needed(self):
        for name in ("open-r63", "rs3"):
            os.rename(os.path.join(self.built, name), os.path.join(self.root, name))
            self.assert_refused(self.package(), f"no program at {self.built}/{name}")
            os.rename(os.path.join(self.root, name), os.path.join(self.built, name))

    def test_only_the_launcher_is_a_window_program_on_windows(self):
        self.assert_refused(self.windows(OBJDUMP_WINDOW=WINDOWS), "open-r63.exe is not a window program")
        self.assert_refused(self.windows(OBJDUMP_P=WINDOW), "rs3.exe is not a terminal program")

    def test_a_new_sdl_needs_its_own_notices(self):
        self.write("repo/Cargo.lock", '[[package]]\nname = "sdl3-src"\nversion = "3.4.22"\n')
        self.assert_refused(self.package(), "sdl3-src-3.4.22-notices.txt")

    def test_a_failing_licence_collector_stops_it(self):
        self.write("repo/tools/third-party-licenses.py", "import sys\nsys.exit('no licence for x')\n")
        self.assert_refused(self.package(), "no licence for x")


if __name__ == "__main__":
    unittest.main()
