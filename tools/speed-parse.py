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
DESKTOP_SAVED = re.compile(
    r"^TIMING (\d+x\d+) desktop, full-screen noise pattern, (\d+) runs: p50 ([\d.]+) ms, p95 ([\d.]+) ms")
DESKTOP_BUFFERS = re.compile(
    r"^TIMING desktop 3440x1440@1 \+ 5120x2160@1\.25, buffers to PNG, (\d+) runs: p50 ([\d.]+) ms, p95 ([\d.]+) ms")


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
        m = DESKTOP_SAVED.match(line)
        if m:
            found[(m.group(1), "desktop saved")] = (float(m.group(4)), int(m.group(2)))
            continue
        m = DESKTOP_BUFFERS.match(line)
        if m:
            found[("two screens", "desktop buffers")] = (float(m.group(3)), int(m.group(1)))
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


def check_desktop(found, sizes, saved_budget):
    """Returns (report lines, exit status) for the desktop capture: request to saved file at each nested size, and
    the work from two big screens' buffers to the PNG."""
    report, status = [], 0
    wanted = [((size, "desktop saved"), f"{size} desktop saved") for size in sizes]
    wanted.append((("two screens", "desktop buffers"), "3440x1440 + 5120x2160 desktop, buffers to PNG"))
    for key, label in wanted:
        got = found.get(key)
        if got is None or got[1] < 1:
            report.append(f"{label}: no measurement")
            status = max(status, 2)
            continue
        verdict = "ok" if got[0] <= saved_budget else "OVER"
        report.append(f"{label}: p95 {got[0]:.1f} ms, budget {saved_budget:g} ms, {got[1]} samples, {verdict}")
        if got[0] > saved_budget:
            status = max(status, 1)
    return report, status


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("sizes", nargs="+")
    ap.add_argument("--open-budget", type=float, default=100)
    ap.add_argument("--saved-budget", type=float, default=400)
    args = ap.parse_args()
    found = measurements(sys.stdin)
    report, status = check(found, args.sizes, args.open_budget, args.saved_budget)
    more, more_status = check_desktop(found, args.sizes, args.saved_budget)
    print("\n".join(report + more))
    return max(status, more_status)


if __name__ == "__main__":
    sys.exit(main())
