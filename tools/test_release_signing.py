#!/usr/bin/env python3
"""Tests for the scripts that make the release key and sign a release, with made-up archives and keys that
are thrown away."""

import fcntl
import hashlib
import importlib.util
import io
import json
import os
import pty
import shutil
import stat
import subprocess
import tarfile
import tempfile
import termios
import threading
import unittest
import urllib.error
import urllib.request
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
TAG = "v0.2.0-pre.1"
LINUX, WINDOWS = f"open-r63-{TAG}-linux-x64", f"open-r63-{TAG}-windows-x64"
SECRET = "a made-up passphrase"


class ReleaseSigning(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.keys = tempfile.mkdtemp(prefix="release-keys-")
        cls.addClassCleanup(shutil.rmtree, cls.keys)
        cls.key = os.path.join(cls.keys, "key.pem")
        cls.made = cls.run_script("make-key.sh", cls.key, answers=3)
        cls.spare = os.path.join(cls.keys, "spare.pem")
        cls.spare_public = cls.run_script("make-key.sh", cls.spare, answers=3).stdout.strip()

    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="release-signing-")
        self.addCleanup(shutil.rmtree, self.root)
        self.scripts = os.path.join(self.root, "repo", "tools", "release")
        shutil.copytree(os.path.join(HERE, "release"), self.scripts)
        self.public = self.made.stdout.strip()
        self.known(f"# a comment\n{self.public}  # main\n{self.spare_public}  # spare\n")
        self.draft = os.path.join(self.root, "the draft")
        os.mkdir(self.draft)
        files = {"rs3": b"one", "open-r63": b"two", "mods/SmartTarget.u": b"three"}
        self.pack(files)

    def known(self, text):
        path = os.path.join(self.root, "repo", "crates", "rs3-launch", "release-keys.txt")
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)

    def pack(self, files, kind=tarfile.REGTYPE):
        with tarfile.open(os.path.join(self.draft, LINUX + ".tar.gz"), "w:gz") as t:
            for name, data in files.items():
                m = tarfile.TarInfo(f"{LINUX}/{name}")
                m.size, m.mode, m.type = len(data), 0o755, kind
                t.addfile(m, io.BytesIO(data))
        with zipfile.ZipFile(os.path.join(self.draft, WINDOWS + ".zip"), "w") as z:
            for name, data in files.items():
                z.writestr(f"{WINDOWS}/{name}" + ("" if "." in name else ".exe"), data)
        self.sums()

    def sums(self):
        with open(os.path.join(self.draft, "SHA256SUMS"), "w", encoding="utf-8") as f:
            for name in (LINUX + ".tar.gz", WINDOWS + ".zip"):
                f.write(f"{self.sha256(name)}  {name}\n")

    def sha256(self, name):
        with open(os.path.join(self.draft, name), "rb") as f:
            return hashlib.sha256(f.read()).hexdigest()

    @staticmethod
    def run_script(script, *args, at=os.path.join(HERE, "release"), answers=1, secret=SECRET):
        """Runs it in a terminal of its own and types the passphrase each time openssl asks, `answers` times."""
        master, terminal = pty.openpty()
        p = subprocess.Popen([os.path.join(at, script), *args], stdin=terminal, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True, start_new_session=True,
                             preexec_fn=lambda: fcntl.ioctl(0, termios.TIOCSCTTY, 0))
        os.close(terminal)

        def type_it():
            asked, left = b"", answers
            try:
                while more := os.read(master, 1000):
                    asked += more
                    if asked.rstrip().endswith(b":"):
                        # Ctrl+D ends the input.
                        os.write(master, f"{secret}\n".encode() if left else b"\x04")
                        asked, left = b"", left - 1 if left else 0
            except OSError:
                pass  # The terminal is closed: the script has ended.

        typist = threading.Thread(target=type_it)
        typist.start()
        out, err = p.communicate(timeout=60)
        typist.join()
        os.close(master)
        return subprocess.CompletedProcess(p.args, p.returncode, out, err)

    def sign(self, key=None, secret=SECRET):
        return self.run_script("sign-update.sh", key or self.key, self.draft, at=self.scripts, secret=secret)

    def assert_refused(self, result, message):
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(message, result.stderr)
        self.assertFalse([f for f in os.listdir(self.draft) if f.startswith("updates")], "nothing is written")

    def test_the_key_is_locked_and_only_for_its_owner(self):
        self.assertEqual(self.made.returncode, 0, self.made.stderr)
        self.assertRegex(self.public, "^[0-9a-f]{64}$")
        self.assertEqual(stat.S_IMODE(os.stat(self.key).st_mode), 0o600)
        with open(self.key, encoding="utf-8") as f:
            text = f.read()
        self.assertIn("BEGIN ENCRYPTED PRIVATE KEY", text)
        self.assertNotIn(self.public, text)
        again = self.run_script("make-key.sh", self.key, answers=3)
        self.assertNotEqual(again.returncode, 0)
        self.assertIn("is there already", again.stderr)
        with open(self.key, encoding="utf-8") as f:
            self.assertEqual(f.read(), text)

    def test_no_key_in_a_repository(self):
        subprocess.run(["git", "init", "-q", self.root], check=True)
        result = self.run_script("make-key.sh", os.path.join(self.draft, "key.pem"), answers=3)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("in a git repository", result.stderr)
        self.assertNotIn("key.pem", os.listdir(self.draft))

    def test_no_half_key_is_left(self):
        path = os.path.join(self.keys, "other.pem")
        self.assertNotEqual(self.run_script("make-key.sh", path, answers=0).returncode, 0)
        self.assertFalse(os.path.exists(path))

    def test_a_release_is_signed(self):
        result = self.sign()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"gh release upload {TAG} ", result.stdout)
        with open(os.path.join(self.draft, "updates.json"), encoding="utf-8") as f:
            made = json.load(f)
        size = lambda name: os.path.getsize(os.path.join(self.draft, name))
        self.assertEqual(made, {"format": 1, "version": TAG[1:], "tag": TAG, "platforms": {
            "linux-x64": {"archive": LINUX + ".tar.gz", "size": size(LINUX + ".tar.gz"),
                          "sha256": self.sha256(LINUX + ".tar.gz"), "program": "open-r63"},
            "windows-x64": {"archive": WINDOWS + ".zip", "size": size(WINDOWS + ".zip"),
                            "sha256": self.sha256(WINDOWS + ".zip"), "program": "open-r63.exe"}}})
        self.assertEqual(size("updates.json.sig"), 64)
        # The launcher's own test reads a list of this script: the same names in it.
        sample = os.path.join(HERE, "..", "crates", "rs3-launch", "tests", "made_up_release", "updates.json")
        with open(sample, encoding="utf-8") as f:
            sample = json.load(f)
        shape = lambda j: {k: shape(v) if isinstance(v, dict) else type(v) for k, v in j.items()}
        self.assertEqual(shape(made), shape(sample))
        self.assertEqual(self.sign().returncode, 0, "once more")

    def test_the_spare_key_signs_too(self):
        result = self.sign(key=self.spare)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"the public key {self.spare_public}", result.stdout)

    def test_a_name_that_only_ends_or_begins_like_the_archive_is_not_it(self):
        sums = os.path.join(self.draft, "SHA256SUMS")
        with open(sums, encoding="utf-8") as f:
            text = f.read()
        for name in ("open-r63-" + TAG + "-windows-x64.zip.old", "of  open-r63-" + TAG + "-windows-x64.zip"):
            other = os.path.join(self.draft, name)
            shutil.copy(os.path.join(self.draft, "open-r63-" + TAG + "-windows-x64.zip"), other)
            with open(sums, "w", encoding="utf-8") as f:
                f.write(text.replace("  open-r63-" + TAG + "-windows-x64.zip", "  " + name))
            self.assert_refused(self.sign(), "does not name")
            os.remove(other)

    def test_the_printed_command_can_be_pasted(self):
        folder = os.path.join(self.root, "a $(touch bad) 'draft'")
        os.rename(self.draft, folder)
        self.draft = folder
        result = self.sign()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        line = next(l for l in result.stdout.splitlines() if "gh release upload" in l)
        said = subprocess.run(["bash", "-c", "gh() { printf '%s\\n' \"$@\"; }; " + line],
                              capture_output=True, text=True, check=True, cwd=self.root).stdout.splitlines()
        self.assertEqual(said[2:], [TAG, folder + "/updates.json", folder + "/updates.json.sig"])
        self.assertFalse(os.path.exists(os.path.join(self.root, "bad")))

    def test_two_different_keys_are_needed(self):
        for one in (self.public + "\n", f"{self.public}\n{self.public} # again\n"):
            self.known(one)
            self.assert_refused(self.sign(), "needs two different keys")

    def test_the_test_server_answers_as_the_launcher_expects(self):
        self.assertEqual(self.sign().returncode, 0)
        spec = importlib.util.spec_from_file_location("test_server", os.path.join(HERE, "release", "test-server.py"))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        root = os.path.join(self.root, "releases")
        os.mkdir(root)
        os.rename(self.draft, os.path.join(root, TAG))
        with module.server(root, 0) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            base = f"http://127.0.0.1:{server.server_address[1]}"
            get = lambda path: urllib.request.build_opener(urllib.request.ProxyHandler({})).open(base + path).read()
            listed = json.loads(get("/repos/a/b/releases"))
            self.assertEqual([(r["tag_name"], r["draft"]) for r in listed], [(TAG, False)])
            names = {a["name"] for a in listed[0]["assets"]}
            self.assertLessEqual({"updates.json", "updates.json.sig", LINUX + ".tar.gz"}, names)
            self.assertEqual(len(get(f"/{TAG}/updates.json.sig")), 64)
            for bad in ("/", f"/{TAG}/none", f"/{TAG}/../x", "/../repo/x"):
                with self.assertRaises(urllib.error.HTTPError):
                    get(bad)
            # A release that is moved away was pulled.
            os.rename(os.path.join(root, TAG), self.draft)
            self.assertEqual(json.loads(get("/repos/a/b/releases")), [])
            server.shutdown()

    def test_the_wrong_key_or_passphrase_signs_nothing(self):
        self.known("ab" * 32 + "\n" + "cd" * 32 + "\n")
        self.assert_refused(self.sign(), "is not one of those")
        self.known("# none\n")
        self.assert_refused(self.sign(), "has no key")
        self.known("not a key\n")
        self.assert_refused(self.sign(), "is no key")
        self.known(f"{self.public}\n{self.spare_public}\n")
        self.assert_refused(self.sign(secret="another one"), "nothing is signed")
        self.assert_refused(self.sign(key=os.path.join(self.keys, "none")), "no key at")

    def test_archives_that_are_not_the_drafts_are_refused(self):
        with open(os.path.join(self.draft, WINDOWS + ".zip"), "ab") as f:
            f.write(b"x")
        self.assert_refused(self.sign(), "Nothing is signed")
        self.sums()
        with open(os.path.join(self.draft, "SHA256SUMS"), encoding="utf-8") as f:
            first = f.readline()
        with open(os.path.join(self.draft, "SHA256SUMS"), "w", encoding="utf-8") as f:
            f.write(first)
        self.assert_refused(self.sign(), "does not name")
        os.remove(os.path.join(self.draft, "SHA256SUMS"))
        self.assert_refused(self.sign(), "no SHA256SUMS")
        os.remove(os.path.join(self.draft, LINUX + ".tar.gz"))
        self.assert_refused(self.sign(), "needs the Linux archive")

    def test_what_the_launcher_would_refuse_is_not_signed(self):
        good = {"rs3": b"one", "open-r63": b"two"}
        for files, why in (({"rs3": b"one"}, "has no program open-r63"), ({**good, "RS3": b""}, "a name twice"),
                           ({**good, "../x.txt": b""}, "with the name")):
            self.pack(files)
            self.assert_refused(self.sign(), why)
        self.pack(good, tarfile.SYMTYPE)
        self.assert_refused(self.sign(), "is no plain file")


if __name__ == "__main__":
    unittest.main()
