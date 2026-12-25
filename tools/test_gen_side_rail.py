#!/usr/bin/env python3
"""Tests of tools/gen-side-rail.py: `--check` sees each stale file, and the rail is whole and nothing but a rail.

Needs Pillow for the texture, as the script does: python3 -m unittest tools/test_gen_side_rail.py
"""

import collections
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "gen-side-rail.py")
MOD = os.path.join(os.path.dirname(HERE), "mods-src", "smart-target")

spec = importlib.util.spec_from_file_location("gen_side_rail", SCRIPT)
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)


class Check(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="side-rail-")
        self.addCleanup(shutil.rmtree, self.root)
        os.makedirs(os.path.join(self.root, "Classes"))
        os.makedirs(os.path.join(self.root, "Textures"))
        shutil.copy(os.path.join(MOD, "Classes", "SmartTargetIrons.uc"), os.path.join(self.root, "Classes"))
        self.assertEqual(self.run_script()[0], 0)

    def run_script(self, *args):
        p = subprocess.run([sys.executable, SCRIPT, *args, self.root], capture_output=True, text=True)
        return p.returncode, p.stdout + p.stderr

    def test_fresh_files_pass(self):
        self.assertEqual(self.run_script("--check"), (0, ""))

    def test_a_changed_or_missing_file_is_named(self):
        for rel in ("StaticMeshes/SideRailAKM.ase", "StaticMeshes/SideRailSaiga.ase", "Textures/SideRailSkin.dds"):
            path = os.path.join(self.root, *rel.split("/"))
            with open(path, "rb") as f:
                good = f.read()
            with open(path, "wb") as f:
                f.write(good[:5000] + bytes([good[5000] ^ 1]) + good[5001:])
            code, out = self.run_script("--check")
            self.assertEqual((code, out), (1, f"stale: {os.path.basename(rel)}\n"))
            os.remove(path)
            self.assertEqual(self.run_script("--check")[0], 1)
            with open(path, "wb") as f:
                f.write(good)


class Shape(unittest.TestCase):
    def meshes(self):
        with open(os.path.join(MOD, "Classes", "SmartTargetIrons.uc")) as f:
            places = gen.sights(f.read())
        for name, gun, *rest in gen.GUNS:
            yield name, gen.rail(*places[gun], *rest)

    def test_no_part_stands_off_the_rail(self):
        for name, mesh in self.meshes():
            for points, _, _ in mesh.faces:
                for _, y, z in points:
                    w, u = (y - z) * gen.S, (y + z) * gen.S
                    self.assertLessEqual(abs(w - gen.MID), gen.HEAD + 0.01, name)
                    self.assertTrue(gen.BOTTOM - 0.01 <= u <= gen.TOP + 0.01, name)

    def test_only_parts_that_sit_on_the_body_are_open(self):
        """An edge with one face is a tooth's foot on the body's top, or a bolt's on its side."""
        for name, mesh in self.meshes():
            edges = collections.Counter()
            for points, _, _ in mesh.faces:
                p = [tuple(round(c, 4) for c in q) for q in points]
                edges.update(frozenset(e) for e in zip(p, p[1:] + p[:1]))
            for edge in (e for e, n in edges.items() if n != 2):
                at = [((y - z) * gen.S, (y + z) * gen.S) for _, y, z in edge]
                on_top = all(abs(u - (gen.TOP - gen.DEPTH)) < 0.001 for _, u in at)
                on_side = all(abs(w - (gen.MID + gen.BODY)) < 0.001 for w, _ in at)
                self.assertTrue(on_top or on_side, f"{name}: open at {sorted(edge)}")


if __name__ == "__main__":
    unittest.main()
