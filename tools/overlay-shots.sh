#!/bin/bash
# overlay-shots.sh OUTDIR: screenshots of the overlay in an already running nested compositor (tools/overlay-check.sh
# style start, with the vinput daemon), at scale 1 and 1.5: idle, mid-drag, label and magnifier in a corner, window mode.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
OUT=${1:?output directory}
export NEST=${NEST:-astrosel}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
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
EXTRA= "$ROOT/tools/nest.sh" bg menu python3 -I "$ROOT/tools/menu.py"
sleep 3
for scale in 1 1.5; do
  "$ROOT/tools/nest.sh" in cosmic-randr mode --scale $scale WINIT-0 1920 1080 > /dev/null; sleep 1.5
  p() { python3 -c "print(round($1 * $scale))"; }   # logical -> outer pixels
  run() {   # name, then input commands
    name=$1; shift
    (EXTRA="ASTROGRAPH_NESTED_DISPLAY=wayland-1" timeout 30 "$ROOT/tools/nest.sh" in "$EX" --abort-ms 9000 --pointer > "$V/shot.log" 2>&1 &)
    sleep 2
    send "$@"
    sleep 0.4
    "$ROOT/tools/nest.sh" shot "$OUT/${name}-scale${scale}.png"
    send "up"
    pkill -f "examples/overlay"
    while pgrep -f "examples/overlay" > /dev/null; do sleep 0.2; done
    sleep 1
  }
  run idle "move $(p 640) $(p 380)" "wait 0.3" "move $(p 650) $(p 390)"
  run drag "move $(p 560)  $(p 300)" "wait 0.2" "down" "move $(p 700) $(p 400)" "move $(p 900) $(p 520)"
  W=$(python3 -c "print(round(1920/$scale))"); H=$(python3 -c "print(round(1080/$scale))")
  run corner "move $(p 1000) $(p 700)" "wait 0.2" "down" "move $(p $((W-300))) $(p $((H-200)))" "move $(p $((W-4))) $(p $((H-4)))"
  run window "move $(p 800) $(p 400)" "wait 0.2" "key space" "wait 0.3" "move $(p 810) $(p 410)"
done
kill "$(cat "$V/menu.pid")" 2> /dev/null
