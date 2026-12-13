#!/usr/bin/env python3
"""Tests for symbolize-crash.py on a synthetic crash file, module list and export table."""

import importlib.util
import os
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("symbolize_crash", os.path.join(HERE, "symbolize-crash.py"))
sc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sc)

MODULES = """\
10100000 00179000 core.dll
10300000 004ec000 engine.dll
00400000 00011000 ucc.exe
"""

EXPORTS = """\
dll,rva,name,code
core.dll,00001000,?Alpha@@YAXXZ,1
core.dll,00002000,?Beta@@YAXXZ,1
engine.dll,00010000,?Gamma@@YAXXZ,1
"""

CRASH = """\
== error ==
unhandled guest exception 0xc000001d at 0x10310345: General protection fault!

History: UObject::execFoo <- UObject::ProcessEvent

== recent blocks ==
(oldest first) 10101000 10102ac0 10102ac0 7c36cf1f 00400010

== threads ==
*0xd14 Runnable runs=6261 eip=0x10100fff
 0xe04 Runnable runs=6256 eip=0xffff0aa0 (kernel32.dll!Sleep)
"""


class Symbolize(unittest.TestCase):
    def setUp(self):
        self.mods = sc.parse_modules(MODULES)
        self.exports = sc.parse_exports(EXPORTS)

    def test_address_inside_a_module_gets_the_nearest_export_below(self):
        self.assertEqual(sc.symbolize(0x10102AC0, self.mods, self.exports), "core.dll!?Beta@@YAXXZ+0xac0")

    def test_exact_export_start_has_no_offset(self):
        self.assertEqual(sc.symbolize(0x10101000, self.mods, self.exports), "core.dll!?Alpha@@YAXXZ")

    def test_before_the_first_export_falls_back_to_module_offset(self):
        self.assertEqual(sc.symbolize(0x10100FFF, self.mods, self.exports), "core.dll+0xfff")

    def test_module_without_exports_uses_module_offset(self):
        self.assertEqual(sc.symbolize(0x00400010, self.mods, self.exports), "ucc.exe+0x10")

    def test_far_from_any_export_does_not_invent_a_name(self):
        # 0x1000 bytes past Gamma is fine, 0x4ec000-sized module tail is far: name only within the window
        self.assertEqual(sc.symbolize(0x10300000 + 0x10000 + 0x20, self.mods, self.exports), "engine.dll!?Gamma@@YAXXZ+0x20")
        self.assertTrue(sc.symbolize(0x10300000 + 0x400000, self.mods, self.exports).startswith("engine.dll+0x"))

    def test_outside_every_module_is_unknown(self):
        self.assertIsNone(sc.symbolize(0x7C36CF1F, self.mods, self.exports))

    def test_report_annotates_error_blocks_and_thread_eips_only_where_unnamed(self):
        out = sc.annotate(CRASH, self.mods, self.exports)
        self.assertIn("at 0x10310345 [engine.dll!?Gamma@@YAXXZ+0x345]", out)
        self.assertIn("10102ac0 [core.dll!?Beta@@YAXXZ+0xac0]", out)
        self.assertIn("eip=0x10100fff [core.dll+0xfff]", out)
        # already-named thread line and unknown addresses are left as they were
        self.assertIn("eip=0xffff0aa0 (kernel32.dll!Sleep)", out)
        self.assertNotIn("7c36cf1f [", out)
        # the History line has no addresses and is untouched
        self.assertIn("History: UObject::execFoo <- UObject::ProcessEvent", out)

    def test_repeated_addresses_are_all_annotated(self):
        out = sc.annotate(CRASH, self.mods, self.exports)
        self.assertEqual(out.count("10102ac0 [core.dll!?Beta@@YAXXZ+0xac0]"), 2)


if __name__ == "__main__":
    unittest.main()
