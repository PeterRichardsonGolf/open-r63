#!/usr/bin/env python3
"""Tests for third-party-licenses.py on synthetic crates in temp folders."""

import contextlib
import importlib.util
import io
import json
import os
import shutil
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("third_party_licenses", os.path.join(HERE, "third-party-licenses.py"))
tpl = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tpl)


class ThirdPartyLicenses(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="licences-")
        self.addCleanup(shutil.rmtree, self.root)
        self.texts = os.path.join(self.root, "texts")
        os.makedirs(self.texts)
        self.packages, self.nodes = {}, {}
        self.crate("rs3-tools", own=True)

    def write(self, rel, text):
        path = os.path.join(self.root, *rel.split("/"))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        return path

    def crate(self, name, licence="MIT", files=None, own=False, kind="lib"):
        """A crate with `files` ({relative path: text})."""
        for rel, text in (files or {}).items():
            self.write(f"{name}/{rel}", text)
        self.packages[name] = {
            "id": name, "name": name, "version": "1.0.0", "license": licence, "license_file": None,
            "repository": f"https://example.org/{name}", "source": None if own else "registry",
            "manifest_path": self.write(f"{name}/Cargo.toml", ""), "targets": [{"kind": [kind]}],
        }
        self.nodes[name] = {"id": name, "deps": []}

    def dep(self, user, used, *kinds):
        self.nodes[user]["deps"].append({"pkg": used, "dep_kinds": [{"kind": k} for k in kinds or (None,)]})

    def metadata(self):
        return {"packages": list(self.packages.values()), "resolve": {"nodes": list(self.nodes.values())}}

    def select(self, *tree):
        lines = "".join(f"{n} v1.0.0 (*)\n" for n in ("rs3-tools", *tree))
        return tpl.select(self.metadata(), lines)

    def render(self, *tree, **kw):
        return tpl.render(self.select(*tree), self.texts, **kw)

    def test_only_linked_crates_are_selected(self):
        for name in ("direct", "nested", "for-tests", "for-build", "test-feature"):
            self.crate(name)
        self.crate("derive", kind="proc-macro")
        self.crate("derive-helper")
        self.dep("rs3-tools", "direct")
        self.dep("direct", "nested", "dev", None)
        self.dep("direct", "test-feature")
        self.dep("rs3-tools", "for-tests", "dev")
        self.dep("rs3-tools", "for-build", "build")
        self.dep("rs3-tools", "derive")
        self.dep("derive", "derive-helper")
        names = [p["name"] for p in self.select("direct", "nested")]
        self.assertEqual(names, ["direct", "nested", "rs3-tools"])

    def test_sdl_source_is_linked_although_a_build_dependency(self):
        self.crate("sdl3-sys")
        self.crate("sdl3-src")
        self.crate("cmake")
        self.dep("rs3-tools", "sdl3-sys")
        self.dep("sdl3-sys", "sdl3-src", "build")
        self.dep("sdl3-sys", "cmake", "build")
        self.assertEqual([p["name"] for p in self.select("sdl3-sys")], ["rs3-tools", "sdl3-src", "sdl3-sys"])

    def test_a_crate_only_cargo_tree_knows_is_an_error(self):
        with self.assertRaisesRegex(tpl.LicenceError, "surprise 1.0.0"):
            self.select("surprise")

    def test_licence_files_are_copied_nested_ones_too(self):
        self.crate("a", files={
            "LICENSE-MIT": "MIT of a", "UNLICENSE": "un of a", "src/copying.rs": "code", "src/x_license.h": "code",
            "SDL/LICENSE.txt": "SDL text", "LICENSES/Zlib.txt": "zlib of a", "README.md": "readme",
        })
        self.dep("rs3-tools", "a")
        out = self.render("a")
        for text in ("MIT of a", "un of a", "SDL text", "zlib of a", "https://example.org/a"):
            self.assertIn(text, out)
        self.assertNotIn("code", out.split("Text 1")[1])
        self.assertNotIn("readme", out)

    def test_equal_texts_are_printed_once(self):
        self.crate("a", files={"LICENSE": "Same  text\nhere\n"})
        self.crate("b", files={"COPYING": "Same text here"})
        self.dep("rs3-tools", "a")
        self.dep("rs3-tools", "b")
        out = self.render("a", "b")
        self.assertIn("a 1.0.0 (MIT): text 1\n", out)
        self.assertIn("b 1.0.0 (MIT): text 1\n", out)
        self.assertNotIn("Text 2", out)

    def test_crates_without_a_file_use_a_known_text_or_fail(self):
        self.write("texts/Apache-2.0.txt", "Apache text")
        self.write("texts/Apache-2.0-WITH-LLVM-exception.txt", "Apache LLVM text")
        self.write("texts/named.txt", "MIT of named")
        cases = {
            "choice": "MIT OR Apache-2.0", "slash": "MIT/Apache-2.0", "llvm": "Apache-2.0 WITH LLVM-exception",
            "named": "MIT",
        }
        for name, licence in cases.items():
            self.crate(name, licence)
            self.dep("rs3-tools", name)
        out = self.render(*cases)
        for text in ("Apache text", "Apache LLVM text", "MIT of named"):
            self.assertIn(text, out)
        for name, licence in {"plain": "MIT", "both": "Apache-2.0 AND MIT", "none": None}.items():
            self.crate(name, licence)
            self.dep("rs3-tools", name)
        with self.assertRaises(tpl.LicenceError) as e:
            self.render(*cases, "plain", "both", "none")
        for part in ("plain 1.0.0 (MIT)", "both 1.0.0 (Apache-2.0 AND MIT)", "none 1.0.0 (no licence named)"):
            self.assertIn(part, str(e.exception))
        self.assertNotIn("choice", str(e.exception))

    def test_slint_is_used_under_the_gpl(self):
        choice = "GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0"
        self.crate("slint", choice, files={
            "LICENSES/GPL-3.0-only.txt": "GPL text", "LICENSES/LicenseRef-Slint-Software-3.0.md": "paid text",
        })
        self.crate("other", "MIT OR GPL-3.0-only", files={"LICENSE-MIT": "MIT text", "LICENSE-GPL": "GPL 3"})
        self.dep("rs3-tools", "slint")
        self.dep("rs3-tools", "other")
        out = self.render("slint", "other")
        self.assertIn("slint 1.0.0 (GPL-3.0-only): text 3\n", out)
        self.assertIn("other 1.0.0 (MIT OR GPL-3.0-only): text 1, 2\n", out)
        self.assertNotIn("paid text", out)

    def test_slint_without_its_gpl_text_is_an_error(self):
        choice = "GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0"
        self.crate("slint", choice, files={"LICENSES/LicenseRef-Slint-Royalty-free-2.0.md": "free text"})
        self.dep("rs3-tools", "slint")
        with self.assertRaisesRegex(tpl.LicenceError, "slint 1.0.0 has no text of GPL-3.0-only"):
            self.render("slint")

    def test_ported_code_in_our_crates_is_listed(self):
        self.crate("d3d8", own=True, files={"src/gpu/SMAA-LICENSE.txt": "SMAA text"})
        self.dep("rs3-tools", "d3d8")
        out = self.render("d3d8")
        self.assertIn("crates/d3d8/src/gpu/SMAA-LICENSE.txt: text 1", out)
        self.assertIn("SMAA text", out)
        self.assertNotIn("d3d8 1.0.0", out)

    def test_rust_notices_and_extras(self):
        self.crate("a", files={"LICENSE": "shared text"})
        self.dep("rs3-tools", "a")
        page = self.write("lib.html", "<html><head><title>T</title></head><body><h3>core-1</h3><p><b>License:</b>\n"
                                      " MIT &#38; more</p><pre>shared text</pre><pre>new &lt;text&gt;</pre></body></html>")
        extra = self.write("runtime.txt", "runtime text")
        out = self.render("a", rust_notices=page, extras=[("A runtime", extra)])
        self.assertIn("core-1\nLicense: MIT & more\ntext 1\ntext 3\n", out)
        self.assertIn("new <text>", out)
        self.assertIn("A runtime\n---------\ntext 2\n", out)

    def test_main_writes_the_file_or_says_what_is_missing(self):
        self.crate("a", files={"LICENSE": "a text"})
        self.dep("rs3-tools", "a")
        out = os.path.join(self.root, "out.txt")

        # The launcher is a program of its own, with crates of its own.
        self.crate("rs3-launcher", own=True)
        self.crate("window", files={"LICENSE": "window text"})
        self.dep("rs3-launcher", "window")
        self.dep("rs3-launcher", "a")

        def cargo(command, *args):
            self.assertIn("--locked", args)
            if command == "metadata":
                return json.dumps(self.metadata())
            if any("rs3-launcher" in a for a in args):
                return "rs3-launcher v1.0.0 (/y)\na v1.0.0\nwindow v1.0.0\n"
            return "rs3-tools v1.0.0 (/x)\na v1.0.0\n"

        err = io.StringIO()
        with mock.patch.object(tpl, "cargo", cargo), mock.patch.object(tpl, "TEXTS", self.texts):
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
                self.assertEqual(tpl.main(["--target", "t", "--out", out]), 0)
                with open(out, encoding="utf-8") as f:
                    text = f.read()
                self.assertEqual((text.count("a text"), text.count("window text")), (1, 1))
                os.remove(out)
                os.remove(os.path.join(self.root, "a", "LICENSE"))
                self.assertEqual(tpl.main(["--target", "t", "--out", out]), 1)
        self.assertIn("a 1.0.0 (MIT)", err.getvalue())
        self.assertFalse(os.path.exists(out))


if __name__ == "__main__":
    unittest.main()
