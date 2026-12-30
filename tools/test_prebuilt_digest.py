#!/usr/bin/env python3
"""Tests for prebuilt-digest.py on synthetic mod source trees in temp folders."""

import contextlib
import hashlib
import importlib.util
import io
import os
import shutil
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("prebuilt_digest", os.path.join(HERE, "prebuilt-digest.py"))
pd = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pd)


def run(*args):
    """Runs the tool's main() and returns (exit code, stdout)."""
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        code = pd.main(list(args))
    return code, out.getvalue()


class PrebuiltDigest(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="prebuilt-digest-")
        self.addCleanup(shutil.rmtree, self.root)
        self.make_tree(self.root, ["A.uc", "B.uc"])

    def make_tree(self, root, smart_files):
        for name in smart_files:
            self.write_uc(root, "smart-target", name, f"class {name[:-3]} extends Object;\n")
        self.write_file(root, "mods-src/smart-target/Textures/Art.dds", b"DDS synthetic")
        self.write_file(root, "mods-src/smart-target/StaticMeshes/Part.ase", b"*GEOMOBJECT synthetic")
        self.write_file(root, "mods-src/smart-target/SmartTarget.int", b"[S]\nX=Y\n")
        self.write_uc(root, "ect-fix", "Fix.uc", "class Fix extends Object;\n")
        self.write_file(root, "mods-src/ect-fix/stubs/Base/Classes/Base.uc", b"class Base extends Object;\n")
        for pkg in ("SmartTarget.u", "ECTFix.u"):
            self.write_file(root, f"data/prebuilt/{pkg}", b"synthetic package")
        self.write_file(root, "data/prebuilt/SmartTarget.int", b"[S]\nX=Y\n")

    def write_file(self, root, rel, data):
        path = os.path.join(root, *rel.split("/"))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)

    def write_uc(self, root, mod, name, text):
        d = os.path.join(root, "mods-src", mod, "Classes")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, name), "w") as f:
            f.write(text)

    def test_check_passes_after_write(self):
        self.assertEqual(run("--root", self.root, "--write")[0], 0)
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 0, out)
        with open(os.path.join(self.root, "data", "prebuilt", "sources.digest")) as f:
            lines = f.read().splitlines()
        self.assertEqual([l.split(" ")[0] for l in lines], ["SmartTarget.u", "ECTFix.u"])
        self.assertTrue(all(l.split(" ")[1].startswith("sha256:") for l in lines))

    def test_check_fails_after_uc_edit(self):
        run("--root", self.root, "--write")
        self.write_uc(self.root, "smart-target", "B.uc", "class B extends Actor;\n")
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 1)
        self.assertIn("stale: SmartTarget.u", out)
        self.assertNotIn("stale: ECTFix.u", out)

    def test_check_fails_after_texture_edit(self):
        run("--root", self.root, "--write")
        self.write_file(self.root, "mods-src/smart-target/Textures/Art.dds", b"DDS changed")
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 1)
        self.assertIn("stale: SmartTarget.u", out)

    def test_check_fails_after_mesh_edit(self):
        run("--root", self.root, "--write")
        self.write_file(self.root, "mods-src/smart-target/StaticMeshes/Part.ase", b"*GEOMOBJECT changed")
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 1)
        self.assertIn("stale: SmartTarget.u", out)

    def test_check_fails_after_stub_edit(self):
        run("--root", self.root, "--write")
        self.write_file(self.root, "mods-src/ect-fix/stubs/Base/Classes/Base.uc", b"class Base extends Actor;\n")
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 1)
        self.assertIn("stale: ECTFix.u", out)
        self.assertNotIn("stale: SmartTarget.u", out)

    def test_check_fails_on_int_mismatch(self):
        run("--root", self.root, "--write")
        self.write_file(self.root, "data/prebuilt/SmartTarget.int", b"[S]\nX=Old\n")
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 1)
        self.assertIn("stale: SmartTarget.int", out)
        self.assertNotIn("stale: SmartTarget.u", out)

    def test_check_fails_after_package_swap(self):
        run("--root", self.root, "--write")
        self.write_file(self.root, "data/prebuilt/ECTFix.u", b"other package bytes")
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 1)
        self.assertIn("stale: ECTFix.u", out)
        self.assertNotIn("stale: SmartTarget.u", out)

    def test_write_records_package_bytes(self):
        run("--root", self.root, "--write")
        with open(os.path.join(self.root, "data", "prebuilt", "sources.digest")) as f:
            fields = [l.split(" ") for l in f.read().splitlines()]
        want = []
        for pkg in ("SmartTarget.u", "ECTFix.u"):
            with open(os.path.join(self.root, "data", "prebuilt", pkg), "rb") as f:
                want.append([pkg, "sha256:" + hashlib.sha256(f.read()).hexdigest()])
        self.assertEqual([[f[0], f[2]] for f in fields], want)
        self.assertTrue(all(len(f) == 3 for f in fields))

    def test_check_fails_without_recorded_package_bytes(self):
        run("--root", self.root, "--write")
        path = os.path.join(self.root, "data", "prebuilt", "sources.digest")
        with open(path) as f:
            lines = [" ".join(l.split(" ")[:2]) for l in f.read().splitlines()]
        with open(path, "w") as f:
            f.write("\n".join(lines) + "\n")
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 1)
        self.assertIn("stale: SmartTarget.u", out)
        self.assertIn("stale: ECTFix.u", out)

    def test_check_fails_when_package_missing(self):
        run("--root", self.root, "--write")
        os.remove(os.path.join(self.root, "data", "prebuilt", "ECTFix.u"))
        code, out = run("--root", self.root, "--check")
        self.assertEqual(code, 1)
        self.assertIn("missing: ECTFix.u", out)

    def test_write_fails_when_package_missing(self):
        os.remove(os.path.join(self.root, "data", "prebuilt", "SmartTarget.u"))
        code, out = run("--root", self.root, "--write")
        self.assertEqual(code, 1)
        self.assertIn("missing: SmartTarget.u", out)
        self.assertFalse(os.path.exists(os.path.join(self.root, "data", "prebuilt", "sources.digest")))

    def test_order_independent_of_listing(self):
        other = tempfile.mkdtemp(prefix="prebuilt-digest-")
        self.addCleanup(shutil.rmtree, other)
        self.make_tree(other, ["B.uc", "A.uc"])
        self.assertEqual(pd.digest(self.root, "smart-target"), pd.digest(other, "smart-target"))

    def test_added_file_changes_digest(self):
        before = pd.digest(self.root, "smart-target")
        self.write_uc(self.root, "smart-target", "C.uc", "class C extends Object;\n")
        self.assertNotEqual(before, pd.digest(self.root, "smart-target"))


if __name__ == "__main__":
    unittest.main()
