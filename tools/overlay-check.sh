#!/bin/bash
# overlay-check.sh: the overlay's end-to-end tests inside a nested cosmic-comp with synthetic input sent to the
# virtual desktop around it, then opens, moves and memory at two screen sizes. A missing tool, a failed test or
# fewer tests than exist is a failure. With ONLY_TIMING=1 only the timings at the two large sizes run
# (tools/speed-gate.sh).
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
export NEST=${NEST:-astrosel}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
CARGO_TEST_FLAGS=${CARGO_TEST_FLAGS:-}   # e.g. --release for timings without debug overhead

fail() { echo "overlay-check: FAIL: $*" >&2; exit 1; }
for tool in vdesk cosmic-randr python3 cargo; do command -v $tool > /dev/null || fail "$tool is not installed"; done
python3 -c 'import ctypes; ctypes.CDLL("libxkbcommon.so.0")' 2> /dev/null || fail "libxkbcommon.so.0 is not installed"
COMP=${COMP:-$HOME/.local/bin/cosmic-comp}
[ -x "$COMP" ] || fail "no cosmic-comp at $COMP (set COMP)"
export COMP

cleanup() { "$ROOT/tools/nest.sh" stop > /dev/null 2>&1; }
trap cleanup EXIT

BIN=$(cargo test $CARGO_TEST_FLAGS --test overlay_e2e --no-run --message-format=json 2> /dev/null | python3 -I -c '
import json, sys
for line in sys.stdin:
    d = json.loads(line)
    if d.get("executable") and d["target"]["name"] == "overlay_e2e":
        print(d["executable"])') || fail "build"
[ -x "$BIN" ] || fail "the overlay_e2e test binary did not build"
TOTAL=$("$BIN" --list --ignored 2> /dev/null | grep -c ': test$')
TIMING=$("$BIN" --list --ignored 2> /dev/null | grep -c 'timing.*: test$')
[ "$TOTAL" -gt "$TIMING" ] || fail "no end-to-end tests found"

start() {
  cleanup
  # vinput starts between the virtual desktop and the nested compositor (see nest.sh), so the compositor sees a
  # keyboard with a keymap from the start.
  PRESTART="$ROOT/tools/vinput-up.sh \"\$V\" \"\$outer\" ${1%x*} ${1#*x}" "$ROOT/tools/nest.sh" start "$1" || fail "could not start the nested compositor at $1"
  [ -s "$V/wl" ] && [ -n "$(cat "$V/wl")" ] || fail "the nested compositor did not come up (see $V/comp.log)"
  COMP_PID=$(sed -n 2p "$V/pids")
  kill -0 "$COMP_PID" 2> /dev/null || fail "cosmic-comp is not running (see $V/comp.log)"
}
env_for() {   # $1 = WxH
  echo "ASTROGRAPH_COMP_PID=$COMP_PID OVERLAY_VINPUT_SOCKET=$V/vinput.sock OVERLAY_OUTER_SIZE=$1"
}

EXPECT=$((TOTAL - TIMING))
if [ -z "${ONLY_TIMING:-}" ]; then
  start 1920x1080
  echo "load before: $(cut -d' ' -f1-3 /proc/loadavg)"
  OUT=$(EXTRA="$(env_for 1920x1080)" "$ROOT/tools/nest.sh" in "$BIN" --ignored --test-threads=1 --skip timing --nocapture 2>&1)
  STATUS=$?
  echo "$OUT" | grep -E '^(test |MEMORY|test result)|panicked|FAILED' | tail -40
  PASSED=$(echo "$OUT" | grep -o '[0-9]* passed' | tail -1 | cut -d' ' -f1)
  [ "$STATUS" -eq 0 ] || { echo "$OUT" | tail -40; fail "end-to-end tests failed"; }
  [ "${PASSED:-0}" -eq "$EXPECT" ] || fail "expected $EXPECT end-to-end tests to pass, ${PASSED:-0} did"
  "$ROOT/tools/nest.sh" in cosmic-randr list 2> /dev/null | grep -q 'Scale: .*100%' || fail "the output scale was not restored"
fi

for size in 3440x1440 5120x2160; do
  start $size
  echo "load before $size: $(cut -d' ' -f1-3 /proc/loadavg)"
  OUT=$(EXTRA="$(env_for $size)" "$ROOT/tools/nest.sh" in "$BIN" --ignored --test-threads=1 timing --nocapture 2>&1)
  STATUS=$?
  echo "$OUT" | grep -E 'TIMING|panicked|FAILED'
  [ "$STATUS" -eq 0 ] || { echo "$OUT" | tail -20; fail "timing test failed at $size"; }
  echo "$OUT" | grep -q "TIMING ${size}" || fail "no timing line for $size"
  echo "load after $size: $(cut -d' ' -f1-3 /proc/loadavg)"
done
echo "overlay-check: ok (${ONLY_TIMING:+timings only, }$EXPECT end-to-end tests, 2 timings)"
