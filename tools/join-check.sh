#!/bin/bash
# join-check.sh [scenario ...]: the thumbnail and the editor together, in a nested cosmic-comp: capture, click the
# card, redact, save, close, paste. Scenarios: card (service running), stopped (no service), killed (service killed
# in between), two (two editors on two files), gone (a card deleted while its file is open in the editor).
# Screenshots go to target/shots/join/. Never touches the live desktop.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
export NEST=${NEST:-asjoin}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
export CCACHE_DISABLE=1

fail() { echo "join-check: FAIL: $*" >&2; exit 1; }
for tool in vdesk python3 cargo wl-paste timeout grim; do command -v $tool > /dev/null || fail "$tool is not installed"; done
python3 -c 'import ctypes; ctypes.CDLL("libxkbcommon.so.0")' 2> /dev/null || fail "libxkbcommon.so.0 is not installed"
python3 -c 'import gi' 2> /dev/null || fail "python3-gi is not installed (the made-up notes window needs it)"
COMP=${COMP:-$HOME/.local/bin/cosmic-comp}
[ -x "$COMP" ] || fail "no cosmic-comp at $COMP (set COMP)"
export COMP

cleanup() { "$ROOT/tools/nest.sh" stop > /dev/null 2>&1; }
trap cleanup EXIT

cargo build --release --locked || fail "build of the service"
cargo build --release --locked -p cosmic-ext-astrograph-editor || fail "build of the editor"
cleanup
PRESTART="$ROOT/tools/vinput-up.sh \"\$V\" \"\$outer\" 1920 1080" "$ROOT/tools/nest.sh" start 1920x1080 || fail "could not start the nested compositor"
[ -s "$V/wl" ] && [ -n "$(cat "$V/wl")" ] || fail "the nested compositor did not come up (see $V/comp.log)"
mkdir -p "$ROOT/target/shots/join"
python3 -I tools/join-check.py "$V" "$ROOT" "$ROOT/target/shots/join" "$@"
