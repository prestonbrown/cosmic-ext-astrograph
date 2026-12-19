#!/bin/bash
# toolbar-check.sh: the end-to-end tests of the real service with its selection screen and toolbar, inside a nested
# cosmic-comp with synthetic input sent to the virtual desktop around it. A missing tool, a failed test or fewer
# tests than exist is a failure. CARGO_TEST_FLAGS=--release for timings without debug overhead.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
export NEST=${NEST:-astrobar}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
CARGO_TEST_FLAGS=${CARGO_TEST_FLAGS---release}

fail() { echo "toolbar-check: FAIL: $*" >&2; exit 1; }
for tool in vdesk cosmic-randr python3 cargo wl-paste timeout; do command -v $tool > /dev/null || fail "$tool is not installed"; done
python3 -c 'import ctypes; ctypes.CDLL("libxkbcommon.so.0")' 2> /dev/null || fail "libxkbcommon.so.0 is not installed"
COMP=${COMP:-$HOME/.local/bin/cosmic-comp}
[ -x "$COMP" ] || fail "no cosmic-comp at $COMP (set COMP)"
export COMP

cleanup() { "$ROOT/tools/nest.sh" stop > /dev/null 2>&1; }
trap cleanup EXIT

# shellcheck disable=SC2086
BIN=$(cargo test $CARGO_TEST_FLAGS --test toolbar_e2e --no-run --message-format=json 2> /dev/null | python3 -I -c '
import json, sys
for line in sys.stdin:
    d = json.loads(line)
    if d.get("executable") and d["target"]["name"] == "toolbar_e2e":
        print(d["executable"])') || fail "build"
[ -x "$BIN" ] || fail "the toolbar_e2e test binary did not build"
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

start 1920x1080
echo "load before: $(cut -d' ' -f1-3 /proc/loadavg)"
EXPECT=$((TOTAL - TIMING))
[ -n "${TEST_FILTER:-}" ] && EXPECT=1
OUT=$(EXTRA="$(env_for 1920x1080)" "$ROOT/tools/nest.sh" in "$BIN" --ignored --test-threads=1 --skip timing --nocapture ${TEST_FILTER:-} 2>&1)
STATUS=$?
echo "$OUT" | grep -E '^(test |MEMORY|test result)|panicked|FAILED' | tail -60
PASSED=$(echo "$OUT" | grep -o '[0-9]* passed' | tail -1 | cut -d' ' -f1)
[ "$STATUS" -eq 0 ] || { echo "$OUT" | tail -40; fail "end-to-end tests failed"; }
[ "${PASSED:-0}" -eq "$EXPECT" ] || fail "expected $EXPECT end-to-end tests to pass, ${PASSED:-0} did"
"$ROOT/tools/nest.sh" in cosmic-randr list 2> /dev/null | grep -q 'Scale: .*100%' || fail "the output scale was not restored"
echo "toolbar-check: ok ($EXPECT end-to-end tests)"
