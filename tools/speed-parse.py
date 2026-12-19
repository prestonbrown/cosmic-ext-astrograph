#!/usr/bin/env python3
"""Checks the TIMING lines of the overlay and service end-to-end tests against the speed budgets.

Usage: speed-parse.py [--open-budget MS] [--saved-budget MS] SIZE... < output

SIZE is a screen size such as 3440x1440. For each size the output must hold
  - the overlay's line "TIMING WxH request-to-drawn p50 .. p95 P max .. ms (N opens)", with at least
    MIN_OPENS opens, and P within the open budget;
  - the service's "TIMING WxH empty screen, 20 runs: p50 .. ms, p95 P ms, ..." and the same line for the
    full-screen noise pattern, each P within the saved budget. The run with busy loops is only shown.
Exits 1 when a p95 is over its budget, 2 when a line is missing or has too few samples.
"""
import argparse
import re
import sys

MIN_OPENS = 25
ANSI = re.compile(r"\x1b\[[0-9;]*m")
OPEN = re.compile(
    r"^TIMING (\d+x\d+) request-to-drawn p50 ([\d.]+) p95 ([\d.]+) max ([\d.]+) ms \((\d+) opens\)")
SAVED = re.compile(
    r"^TIMING (\d+x\d+) (empty screen|full-screen noise pattern \(worst case for PNG\)), (\d+) runs: "
    r"p50 ([\d.]+) ms, p95 ([\d.]+) ms, max ([\d.]+) ms")


def measurements(lines):
    """Returns {(size, what): (p95_ms, samples)} for every line that carries a measurement."""
    found = {}
    for line in lines:
        # The service test prints the size in color.
        line = ANSI.sub("", line)
        m = OPEN.match(line)
        if m:
            found[(m.group(1), "open")] = (float(m.group(3)), int(m.group(5)))
            continue
        m = SAVED.match(line)
        if m:
            what = "saved, empty screen" if m.group(2) == "empty screen" else "saved, noise pattern"
            found[(m.group(1), what)] = (float(m.group(5)), int(m.group(3)))
    return found


def check(found, sizes, open_budget, saved_budget):
    """Returns (report lines, exit status)."""
    report, status = [], 0
    for size in sizes:
        for what, budget, minimum in (
            ("open", open_budget, MIN_OPENS),
            ("saved, empty screen", saved_budget, 1),
            ("saved, noise pattern", saved_budget, 1),
        ):
            label = "request to drawn" if what == "open" else f"screen {what}"
            got = found.get((size, what))
            if got is None:
                report.append(f"{size} {label}: no measurement")
                status = max(status, 2)
                continue
            p95, samples = got
            if samples < minimum:
                report.append(f"{size} {label}: only {samples} samples")
                status = max(status, 2)
                continue
            verdict = "ok" if p95 <= budget else "OVER"
            report.append(f"{size} {label}: p95 {p95:.1f} ms, budget {budget:g} ms, {samples} samples, {verdict}")
            if p95 > budget:
                status = max(status, 1)
    return report, status


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("sizes", nargs="+")
    ap.add_argument("--open-budget", type=float, default=100)
    ap.add_argument("--saved-budget", type=float, default=400)
    args = ap.parse_args()
    report, status = check(measurements(sys.stdin), args.sizes, args.open_budget, args.saved_budget)
    print("\n".join(report))
    return status


if __name__ == "__main__":
    sys.exit(main())
