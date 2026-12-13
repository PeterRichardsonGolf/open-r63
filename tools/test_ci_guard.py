#!/usr/bin/env python3
"""Tests for ci-guard.py on synthetic git repos in temp folders."""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
GUARD = os.path.join(HERE, "ci-guard.py")
LIMIT = 1_048_576


class CiGuard(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="ci-guard-")
        self.addCleanup(shutil.rmtree, self.root)
        subprocess.run(["git", "init", "-q", self.root], check=True)
        self.write("README.md", b"# synthetic\n")
        self.write("src/lib.rs", b"pub fn f() {}\n")

    def write(self, rel, data):
        path = os.path.join(self.root, *rel.split("/"))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)
        subprocess.run(["git", "-C", self.root, "add", "--", rel], check=True)

    def guard(self):
        p = subprocess.run([sys.executable, GUARD], cwd=self.root, capture_output=True, text=True)
        return p.returncode, p.stdout

    def test_magic_file_fails(self):
        self.write("assets/thing.bin", b"\xc1\x83\x2a\x9e" + b"\0" * 60)
        code, out = self.guard()
        self.assertEqual(code, 1)
        self.assertIn("guard: assets/thing.bin: ", out)

    def test_game_extension_fails_any_case(self):
        self.write("sounds/X.UAX", b"not a package")
        code, out = self.guard()
        self.assertEqual(code, 1)
        self.assertIn("guard: sounds/X.UAX: ", out)

    def test_text_program_movie_and_archive_extensions_fail(self):
        names = ["system/Engine.int", "system/Game.EXE", "Videos/Intro.bik", "pack.rar", "pack.zip"]
        for name in names:
            self.write(name, b"synthetic")
        code, out = self.guard()
        self.assertEqual(code, 1)
        self.assertEqual(out.splitlines(), [f"guard: {n}: game-file extension" for n in sorted(names)])

    def test_repo_allow_list_exempts_only_our_own_int_files(self):
        with open(os.path.join(HERE, "ci-guard-allow.txt"), "rb") as f:
            self.write("tools/ci-guard-allow.txt", f.read())
        self.write("data/prebuilt/SmartTarget.int", b"[Public]\n")
        self.write("mods-src/smart-target/SmartTarget.int", b"[Public]\n")
        self.write("data/prebuilt/Other.int", b"[Public]\n")
        self.write("mods-src/smart-target/Other.int", b"[Public]\n")
        code, out = self.guard()
        self.assertEqual(code, 1)
        self.assertEqual(out.splitlines(), [
            "guard: data/prebuilt/Other.int: game-file extension",
            "guard: mods-src/smart-target/Other.int: game-file extension",
        ])

    def test_large_file_fails(self):
        self.write("big/blob.dat", b"x" * (LIMIT + 1))
        code, out = self.guard()
        self.assertEqual(code, 1)
        self.assertIn("guard: big/blob.dat: ", out)

    def test_allowlisted_large_file_passes(self):
        self.write("big/blob.dat", b"x" * (LIMIT + 1))
        self.write("tools/ci-guard-allow.txt", b"# synthetic table\nbig/blob.dat\n")
        code, out = self.guard()
        self.assertEqual(code, 0, out)
        self.assertEqual(out, "")

    def test_clean_tree_passes(self):
        self.write("data/edge.dat", b"y" * LIMIT)
        code, out = self.guard()
        self.assertEqual(code, 0, out)
        self.assertEqual(out, "")

    def test_allow_glob_stays_in_one_segment(self):
        self.write("a/x.u", b"ours")
        self.write("a/b/x.u", b"not ours")
        self.write("tools/ci-guard-allow.txt", b"a/*.u\n")
        code, out = self.guard()
        self.assertEqual(code, 1)
        self.assertIn("guard: a/b/x.u: ", out)
        self.assertNotIn("guard: a/x.u: ", out)

    def test_allow_comments_and_blank_lines_ignored(self):
        self.write("a/x.u", b"ours")
        self.write("b/y.u", b"also flagged")
        self.write("tools/ci-guard-allow.txt", b"# b/y.u\n\n   \na/x.u  # our package\n")
        code, out = self.guard()
        self.assertEqual(code, 1)
        self.assertEqual(out, "guard: b/y.u: game-file extension\n")

    def test_symlink_is_not_followed(self):
        outside = tempfile.mkdtemp(prefix="ci-guard-outside-")
        self.addCleanup(shutil.rmtree, outside)
        target = os.path.join(outside, "Engine.u")
        with open(target, "wb") as f:
            f.write(b"\xc1\x83\x2a\x9e" + b"x" * (LIMIT + 1))
        os.symlink(target, os.path.join(self.root, "link.bin"))
        os.symlink(target, os.path.join(self.root, "link.u"))
        subprocess.run(["git", "-C", self.root, "add", "link.bin", "link.u"], check=True)
        code, out = self.guard()
        self.assertEqual(code, 1)
        self.assertEqual(out, "guard: link.u: game-file extension\n")


if __name__ == "__main__":
    unittest.main()
