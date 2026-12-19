#!/bin/bash
# service-check.sh: the end-to-end service tests inside a nested cosmic-comp, then timings and idle numbers at two
# screen sizes. With ONLY_TIMING=1 only the screen-saved timing at the two large sizes runs (tools/speed-gate.sh). Exits non-zero if the compositor or a tool is missing, a test fails, or fewer tests ran than exist.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
export NEST=${NEST:-astrosvc}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
CARGO_TEST_FLAGS=${CARGO_TEST_FLAGS---release}

fail() { echo "service-check: FAIL: $*" >&2; exit 1; }
for tool in vdesk cosmic-randr python3 cargo wl-paste wl-copy timeout uptime; do
  command -v $tool > /dev/null || fail "$tool is not installed"
done
COMP=${COMP:-$HOME/.local/bin/cosmic-comp}
[ -x "$COMP" ] || fail "no cosmic-comp at $COMP (set COMP)"
export COMP

cleanup() { "$ROOT/tools/nest.sh" stop > /dev/null 2>&1; }
trap cleanup EXIT

# shellcheck disable=SC2086
BIN=$(cargo test $CARGO_TEST_FLAGS --test service_e2e --no-run --message-format=json 2> /dev/null | python3 -I -c '
import json, sys
for line in sys.stdin:
    d = json.loads(line)
    if d.get("executable") and d["target"]["name"] == "service_e2e":
        print(d["executable"])') || fail "build"
[ -x "$BIN" ] || fail "the service_e2e test binary did not build"
# The service binary the tests drive is built by the same cargo test invocation.
TOTAL=$("$BIN" --list --ignored 2> /dev/null | grep -c ': test$')
TIMING=$("$BIN" --list --ignored 2> /dev/null | grep -c 'timing_.*: test$')
[ "$TOTAL" -gt "$TIMING" ] || fail "no end-to-end tests found"

start() {
  cleanup
  "$ROOT/tools/nest.sh" start "$1" || fail "could not start the nested compositor at $1"
  [ -s "$V/wl" ] && [ -n "$(cat "$V/wl")" ] || fail "the nested compositor did not come up (see $V/comp.log)"
  kill -0 "$(head -1 "$V/pids")" 2> /dev/null || fail "cosmic-comp is not running (see $V/comp.log)"
}

EXPECT=$((TOTAL - TIMING))
if [ -z "${ONLY_TIMING:-}" ]; then
  start 1920x1080
  echo "uptime before: $(uptime)"
  OUT=$("$ROOT/tools/nest.sh" in "$BIN" --ignored --test-threads=1 --skip timing_ --nocapture 2>&1)
  STATUS=$?
  echo "$OUT" | grep -v '^20[0-9][0-9]-' | tail -30
  PASSED=$(echo "$OUT" | grep -o '[0-9]* passed' | tail -1 | cut -d' ' -f1)
  [ "$STATUS" -eq 0 ] || fail "end-to-end tests failed"
  [ "${PASSED:-0}" -eq "$EXPECT" ] || fail "expected $EXPECT end-to-end tests to pass, $PASSED did"
fi

for size in 3440x1440 5120x2160; do
  start $size
  echo "uptime before $size: $(uptime)"
  FILTER=timing_screen
  [ "$size" = 3440x1440 ] && [ -z "${ONLY_TIMING:-}" ] && FILTER=timing_
  OUT=$("$ROOT/tools/nest.sh" in "$BIN" --ignored --test-threads=1 $FILTER --nocapture 2>&1)
  STATUS=$?
  echo "$OUT" | grep -E 'TIMING|uptime|panicked|FAILED'
  [ "$STATUS" -eq 0 ] || { echo "$OUT" | tail -20; fail "timing test failed at $size"; }
  echo "$OUT" | grep -q "TIMING" || fail "no timing line at $size"
  echo "uptime after $size: $(uptime)"
done
echo "service-check: ok (${ONLY_TIMING:+timings only, }$EXPECT end-to-end tests, timings at 2 sizes)"
