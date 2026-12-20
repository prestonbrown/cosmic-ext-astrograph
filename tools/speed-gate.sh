#!/bin/bash
# Speed gate: request-to-drawn of the selection overlay (p95, budget 100 ms) and the time from `screen` or
# `desktop` to the saved file (p95, budget 400 ms), at 3440x1440 and 5120x2160, in a nested cosmic-comp inside
# private virtual desktops. It runs the timing tests of tools/overlay-check.sh and tools/service-check.sh, and
# tests/desktop_speed.rs (two big screens joined into one picture), and checks their TIMING lines with
# tools/speed-parse.py. A missing line or too few samples fails too. Never touches the live desktop.
#
#   tools/speed-gate.sh
#
# OPEN_BUDGET and SAVED_BUDGET (milliseconds) override the budgets. The output is kept in the printed file on a
# failure.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
ts() { date '+%H:%M:%S'; }
out=$(mktemp "${TMPDIR:-/tmp}/astrograph-gate.XXXXXX")

echo "$(ts) speed-gate: building the test binaries"
export ONLY_TIMING=1
{
  echo "$(ts) overlay-check"
  CARGO_TEST_FLAGS=--release NEST=${NEST:-astrogate} "$ROOT/tools/overlay-check.sh"
  echo "overlay-check exit $?"
  echo "$(ts) service-check"
  NEST=${NEST:-astrogate} "$ROOT/tools/service-check.sh"
  echo "service-check exit $?"
  echo "$(ts) desktop-speed"
  cargo test --release --test desktop_speed -- --ignored --nocapture
  echo "desktop-speed exit $?"
} 2>&1 | tee "$out" | grep -E '^[0-9:]+ |TIMING|exit [0-9]+$|FAIL|panicked'

grep -q '^overlay-check exit 0$' "$out" && grep -q '^service-check exit 0$' "$out" && grep -q '^desktop-speed exit 0$' "$out" || {
  echo "$(ts) speed-gate: FAIL a check script did not finish; output kept at $out"
  exit 2
}
python3 -I tools/speed-parse.py --open-budget "${OPEN_BUDGET:-100}" --saved-budget "${SAVED_BUDGET:-400}" 3440x1440 5120x2160 < "$out"
status=$?
if [ $status -eq 0 ]; then
  rm -f "$out"
  echo "$(ts) speed-gate: ok"
else
  echo "$(ts) speed-gate: FAIL ($status); output kept at $out"
fi
exit $status
