#!/bin/bash
# toolbar-shots.sh OUTDIR: screenshots of the toolbar in an already running nested compositor started with the
# vinput daemon (see toolbar-check.sh). For each scale (1, 1.5) and theme (dark, light): idle, hover, window mode,
# options open, countdown, first-run line. Uses a scratch config with a copy of the COSMIC theme files.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
OUT=${1:?output directory}
export NEST=${NEST:-astrobar}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
mkdir -p "$OUT"
cargo build 2> /dev/null || exit 1
cargo build --example toolbar_rects 2> /dev/null || exit 1
BIN=$ROOT/target/debug/cosmic-ext-astrograph
RECTS=$ROOT/target/debug/examples/toolbar_rects
send() { python3 -I - "$V/vinput.sock" "$@" << 'PY'
import socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); f = s.makefile("rw")
for c in sys.argv[2:]:
    f.write(c + "\n"); f.flush(); f.readline()
PY
}
nest() { "$ROOT/tools/nest.sh" "$@"; }
client() { nest in "$BIN" "$@"; }
rect() {   # item, scale, extra flags: prints center x y in outer pixels
  python3 -I - "$1" "$2" "$("$RECTS" 1920 1080 "$2" "${@:3}" | grep "^$1 ")" << 'PY'
import sys
name, scale, line = sys.argv[1], float(sys.argv[2]), sys.argv[3].split()
x, y, w, h = (float(v) for v in line[1:5])
print(round((x + w / 2) * scale), round((y + h / 2) * scale))
PY
}
for p in Dark Light Mode; do
  mkdir -p "$V/cfg/cosmic"
  [ -d "$HOME/.config/cosmic/com.system76.CosmicTheme.$p" ] && cp -r "$HOME/.config/cosmic/com.system76.CosmicTheme.$p" "$V/cfg/cosmic/"
done
nest bg menu python3 -I "$ROOT/tools/menu.py"
for scale in 1 1.5; do
  nest in cosmic-randr mode --scale $scale WINIT-0 1920 1080 > /dev/null; sleep 1.5
  W=$(python3 -c "print(round(1920/$scale))"); H=$(python3 -c "print(round(1080/$scale))")
  for theme in dark light; do
    printf '%s' "$([ $theme = dark ] && echo true || echo false)" > "$V/cfg/cosmic/com.system76.CosmicTheme.Mode/v1/is_dark"
    nest bg svc "$BIN" serve; sleep 1.5
    open() {   # settings text, mode verb
      mkdir -p "$V/cfg/cosmic-ext-astrograph"; printf '%s' "$1" > "$V/cfg/cosmic-ext-astrograph/settings.ron"
      client "$2"; sleep 1.2
    }
    close() { client cancel; sleep 1; }
    S1='(keys_offer_answered: true)'
    here=$(python3 -c "print(round($W/2*$scale), round($H*0.4*$scale))")
    open "$S1" region
    send "move $here" "wait 0.3" "move $((${here% *}+3)) ${here#* }"; sleep 0.5
    nest shot "$OUT/idle-$theme-scale$scale.png"
    read -r hx hy <<< "$(rect Window $scale)"
    send "move $hx $hy" "wait 0.2" "move $((hx+1)) $hy"; sleep 0.6
    nest shot "$OUT/hover-$theme-scale$scale.png"
    close
    open "$S1" window
    send "move $here" "wait 0.3" "move $((${here% *}+3)) ${here#* }"; sleep 0.5
    nest shot "$OUT/window-$theme-scale$scale.png"
    close
    open "$S1" region
    read -r ox oy <<< "$(rect Options $scale)"
    send "move $ox $oy" "wait 0.3" "down" "up"; sleep 0.8
    nest shot "$OUT/options-$theme-scale$scale.png"
    close
    open '(keys_offer_answered: true, timer: Secs5)' region
    send "move $here" "wait 0.3" "move $((${here% *}+3)) ${here#* }" "wait 0.2" "key enter"; sleep 1.6
    nest shot "$OUT/countdown-$theme-scale$scale.png"
    client cancel; sleep 1
    open '()' region
    send "move $here" "wait 0.3" "move $((${here% *}+3)) ${here#* }"; sleep 0.6
    nest shot "$OUT/firstrun-$theme-scale$scale.png"
    close
    nest in kill "$(cat "$V/svc.pid")" 2> /dev/null || kill "$(cat "$V/svc.pid")" 2> /dev/null
    sleep 1
  done
done
kill "$(cat "$V/menu.pid")" 2> /dev/null
nest in cosmic-randr mode --scale 1 WINIT-0 1920 1080 > /dev/null
ls "$OUT"
