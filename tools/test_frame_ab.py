"""Tests of tools/perf/frame-ab.py. Run: python3 tools/test_frame_ab.py"""

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("frame_ab", Path(__file__).parent / "perf" / "frame-ab.py")
ab = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ab)


class FrameAb(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)

    def run_file(self, name, times, start=600):
        lines = [json.dumps({"frame": start + i, "ms": ms}) for i, ms in enumerate(times)]
        (self.dir / f"{name}.jsonl").write_text("\n".join(lines) + "\n")

    def test_percentiles_are_values_that_occurred(self):
        v = list(range(1, 101))
        self.assertEqual([ab.percentile(v, p) for p in (50, 95, 99)], [50, 95, 99])
        self.assertEqual(ab.percentile([7.0], 99), 7.0)

    def test_the_faster_arm_has_a_difference_below_zero(self):
        for r in range(5):
            self.run_file(f"{r}-jit", [10.0] * 95 + [40.0 + r] * 5)
            self.run_file(f"{r}-native", [5.0] * 95 + [20.0 + r] * 5)
        text = ab.report(ab.load(self.dir, 600, None), "jit")
        self.assertIn("p99 native minus jit: -20.00 ms, 90% [-20.00, -20.00]", text)
        self.assertIn("over 33 ms: 25 of 500 frames", text)
        self.assertIn("over 33 ms: 0 of 500 frames", text)
        self.assertNotIn("fewer than", text)

    def test_frames_outside_the_part_do_not_count(self):
        self.run_file("1-jit", [900.0, 10.0, 11.0, 900.0], start=599)
        self.run_file("1-native", [900.0, 10.0, 11.0, 900.0], start=599)
        rounds = ab.load(self.dir, 600, 601)
        self.assertEqual(rounds["1"]["jit"], [10.0, 11.0])
        self.assertIn("fewer than 5 rounds", ab.report(rounds, "jit"))

    def test_a_round_without_its_pair_is_refused(self):
        self.run_file("1-jit", [1.0])
        self.run_file("1-native", [1.0])
        self.run_file("2-jit", [1.0])
        with self.assertRaisesRegex(SystemExit, "round 2 has only jit"):
            ab.load(self.dir, 600, None)

    def test_a_cut_line_is_refused(self):
        (self.dir / "1-jit.jsonl").write_text('{"frame": 600, "ms": 1.0}\n{"frame": 6')
        with self.assertRaisesRegex(SystemExit, "1-jit.jsonl:2"):
            ab.load(self.dir, 600, None)

    def test_a_value_that_is_no_number_of_a_frame_is_refused(self):
        for line in (
            '{"frame": "900", "ms": 1.5}',
            '{"frame": null, "ms": 1.5}',
            '{"frame": true, "ms": 1.5}',
            '{"frame": 900.5, "ms": 1.5}',
            '{"frame": 900, "ms": "NaN"}',
            '{"frame": 900, "ms": NaN}',
            '{"frame": 900, "ms": Infinity}',
            '{"frame": 900, "ms": "1.5"}',
            '{"frame": 900, "ms": true}',
        ):
            (self.dir / "1-jit.jsonl").write_text('{"frame": 899, "ms": 1.0}\n' + line)
            with self.subTest(line), self.assertRaisesRegex(SystemExit, "1-jit.jsonl:2: not a frame line"):
                ab.load(self.dir, 600, None)


if __name__ == "__main__":
    unittest.main()
