#!/usr/bin/env python3
"""Tests for speed-parse.py on hand-written lines. Run: python3 -I tools/test_speed_parse.py"""
import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location(
    "speed_parse", pathlib.Path(__file__).with_name("speed-parse.py"))
sp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sp)

NOISE = "full-screen noise pattern (worst case for PNG)"


def open_line(size, p95, opens=30):
    return (f"TIMING {size} request-to-drawn p50 40.0 p95 {p95} max 120.0 ms ({opens} opens); "
            "motion-to-commit p50 0.10 p95 0.30 max 1.00 ms (200 moves); motion-to-drawn p95 16.0 ms")


def saved_line(size, what, p95, runs=20):
    return f"TIMING {size} {what}, {runs} runs: p50 150 ms, p95 {p95} ms, max 300 ms"


def good(size):
    return [open_line(size, 63.4), saved_line(size, "empty screen", 180), saved_line(size, NOISE, 310)]


class Check(unittest.TestCase):
    def run_check(self, lines, sizes=("3440x1440",), open_budget=100, saved_budget=400):
        return sp.check(sp.measurements(lines), sizes, open_budget, saved_budget)

    def test_lines_inside_the_budgets_pass(self):
        report, status = self.run_check(good("3440x1440"))
        self.assertEqual(status, 0)
        self.assertEqual(len(report), 3)

    def test_an_open_p95_of_exactly_the_budget_passes_and_a_hair_over_fails(self):
        lines = good("3440x1440")
        lines[0] = open_line("3440x1440", 100.0)
        self.assertEqual(self.run_check(lines)[1], 0)
        lines[0] = open_line("3440x1440", 100.1)
        self.assertEqual(self.run_check(lines)[1], 1)

    def test_a_slow_save_fails_for_either_picture(self):
        for slot in (1, 2):
            lines = good("3440x1440")
            lines[slot] = saved_line("3440x1440", "empty screen" if slot == 1 else NOISE, 400.5)
            self.assertEqual(self.run_check(lines)[1], 1, slot)

    def test_a_size_printed_in_color_is_read(self):
        lines = [l.replace("3440x1440", "\x1b[35m3440x1440\x1b[0m", 1) if "runs" in l else l for l in good("3440x1440")]
        report, status = self.run_check(lines)
        self.assertEqual(status, 0, report)

    def test_the_busy_loop_run_is_not_gated(self):
        lines = good("3440x1440") + [saved_line("3440x1440", NOISE + " with 8 busy loops", 5000)]
        self.assertEqual(self.run_check(lines)[1], 0)

    def test_a_missing_size_is_a_missing_measurement_not_a_pass(self):
        report, status = self.run_check(good("3440x1440"), sizes=("3440x1440", "5120x2160"))
        self.assertEqual(status, 2)
        self.assertEqual(sum("no measurement" in r for r in report), 3)

    def test_too_few_opens_is_not_a_measurement(self):
        lines = good("3440x1440")
        lines[0] = open_line("3440x1440", 10.0, opens=24)
        self.assertEqual(self.run_check(lines)[1], 2)

    def test_missing_wins_over_over_budget(self):
        lines = [open_line("3440x1440", 500.0)]
        self.assertEqual(self.run_check(lines)[1], 2)

    def test_each_size_is_checked_on_its_own_numbers(self):
        lines = good("3440x1440") + [open_line("5120x2160", 150.0), saved_line("5120x2160", "empty screen", 200),
                                      saved_line("5120x2160", NOISE, 250)]
        report, status = self.run_check(lines, sizes=("3440x1440", "5120x2160"))
        self.assertEqual(status, 1)
        self.assertEqual([r.endswith("OVER") for r in report], [False, False, False, True, False, False])


if __name__ == "__main__":
    unittest.main()
