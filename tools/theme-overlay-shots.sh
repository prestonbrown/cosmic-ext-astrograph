#!/bin/bash
# theme-overlay-shots.sh OUTDIR TAG: one screenshot of the capture overlay mid-drag per theme profile
# (tools/theme-profile.sh) in a nested cosmic-comp inside vdesk, as OUTDIR/theme-TAG-overlay-PROFILE.png.
# The nested compositor reads a scratch config with made-up themes, never the real one.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
OUT=${1:?output directory}
TAG=${2:?tag, such as before or after}
export NEST=${NEST:-astrotheme}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
export COMP=${COMP:-$HOME/.local/bin/cosmic-comp}
mkdir -p "$OUT"
cargo build --example overlay 2> /dev/null || exit 1
EX=$ROOT/target/debug/examples/overlay
send() { python3 -I - "$V/vinput.sock" "$@" << 'PY'
import socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); f = s.makefile("rw")
for c in sys.argv[2:]:
    f.write(c + "\n"); f.flush(); f.readline()
PY
}
trap '"$ROOT/tools/nest.sh" stop > /dev/null 2>&1' EXIT
"$ROOT/tools/nest.sh" stop > /dev/null 2>&1
PRESTART="$ROOT/tools/vinput-up.sh \"\$V\" \"\$outer\" 1920 1080" "$ROOT/tools/nest.sh" start 1920x1080 || exit 1
EXTRA= "$ROOT/tools/nest.sh" bg menu python3 -I "$ROOT/tools/menu.py"
sleep 3
for profile in dark light orange square round spacious hc; do
  "$ROOT/tools/theme-profile.sh" "$V/cfg" "$profile"
  (EXTRA="ASTROGRAPH_NESTED_DISPLAY=wayland-1" timeout 30 "$ROOT/tools/nest.sh" in "$EX" --abort-ms 9000 --pointer > "$V/shot.log" 2>&1 &)
  sleep 2
  send "move 560 300" "wait 0.2" "down" "move 700 400" "move 1000 560"
  sleep 0.4
  "$ROOT/tools/nest.sh" shot "$OUT/theme-$TAG-overlay-$profile.png"
  send "up"
  pkill -f "$EX"
  while pgrep -f "$EX" > /dev/null; do sleep 0.2; done
  sleep 1
done
