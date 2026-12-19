#!/bin/bash
# capture-check.sh: the end-to-end capture tests inside a nested cosmic-comp, then screens() timings at two sizes.
# Exits non-zero if the compositor or a tool is missing, a test fails, or fewer tests ran than exist.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
export NEST=${NEST:-astrocap}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
CARGO_TEST_FLAGS=${CARGO_TEST_FLAGS:-}   # e.g. --release for timings without debug overhead

fail() { echo "capture-check: FAIL: $*" >&2; exit 1; }
for tool in vdesk cosmic-randr python3 cargo; do command -v $tool > /dev/null || fail "$tool is not installed"; done
COMP=${COMP:-$HOME/.local/bin/cosmic-comp}
[ -x "$COMP" ] || fail "no cosmic-comp at $COMP (set COMP)"
export COMP

cleanup() { "$ROOT/tools/nest.sh" stop > /dev/null 2>&1; }
trap cleanup EXIT

BIN=$(cargo test $CARGO_TEST_FLAGS --test capture_e2e --no-run --message-format=json 2> /dev/null | python3 -I -c '
import json, sys
for line in sys.stdin:
    d = json.loads(line)
    if d.get("executable") and d["target"]["name"] == "capture_e2e":
        print(d["executable"])') || fail "build"
[ -x "$BIN" ] || fail "the capture_e2e test binary did not build"
TOTAL=$("$BIN" --list --ignored 2> /dev/null | grep -c ': test$')
TIMING=$("$BIN" --list --ignored 2> /dev/null | grep -c 'timing.*: test$')
[ "$TOTAL" -gt "$TIMING" ] || fail "no end-to-end tests found"

start() {
  cleanup
  "$ROOT/tools/nest.sh" start "$1" || fail "could not start the nested compositor at $1"
  [ -s "$V/wl" ] && [ -n "$(cat "$V/wl")" ] || fail "the nested compositor did not come up (see $V/comp.log)"
  COMP_PID=$(head -1 "$V/pids")
  kill -0 "$COMP_PID" 2> /dev/null || fail "cosmic-comp is not running (see $V/comp.log)"
}

# Correctness at 1920x1080, where scales 1.5 and 2 divide the pixels exactly.
start 1920x1080
echo "uptime before: $(uptime)"
EXPECT=$((TOTAL - TIMING))
OUT=$(EXTRA="ASTROGRAPH_COMP_PID=$COMP_PID" "$ROOT/tools/nest.sh" in "$BIN" --ignored --test-threads=1 --skip timing --nocapture 2>&1)
STATUS=$?
echo "$OUT" | grep -v 'capture: \(screens\|window\)' | tail -30
PASSED=$(echo "$OUT" | grep -o '[0-9]* passed' | tail -1 | cut -d' ' -f1)
[ "$STATUS" -eq 0 ] || fail "end-to-end tests failed"
[ "${PASSED:-0}" -eq "$EXPECT" ] || fail "expected $EXPECT end-to-end tests to pass, $PASSED did"
"$ROOT/tools/nest.sh" in cosmic-randr list 2> /dev/null | grep -q 'Scale: .*100%' || fail "the output scale was not restored"

# Timings at two sizes.
for size in 3440x1440 5120x2160; do
  start $size
  echo "uptime before $size: $(uptime)"
  OUT=$(EXTRA="ASTROGRAPH_COMP_PID=$COMP_PID" "$ROOT/tools/nest.sh" in "$BIN" --ignored --test-threads=1 timing --nocapture 2>&1)
  STATUS=$?
  echo "$OUT" | grep -E 'TIMING|panicked|FAILED'
  [ "$STATUS" -eq 0 ] || { echo "$OUT" | tail -20; fail "timing test failed at $size"; }
  echo "$OUT" | grep -q "TIMING ${size}" || fail "no timing line for $size"
  echo "uptime after $size: $(uptime)"
done
echo "capture-check: ok ($EXPECT end-to-end tests, 2 timings)"
