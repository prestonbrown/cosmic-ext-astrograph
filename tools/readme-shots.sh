#!/bin/bash
# readme-shots.sh OUTDIR: the screenshots in docs/images (region with the toolbar, window mode, options open) in a
# nested compositor at 1920x1080, with the made-up notes window of tools/demo-window.py on screen. Uses scratch
# folders and the COSMIC theme files of the user's config, read-only copies. Never touches the live desktop.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
OUT=$(realpath -m "${1:?output directory}")
export NEST=${NEST:-astroshots}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
mkdir -p "$OUT"
export COMP=${COMP:-$HOME/.local/bin/cosmic-comp}
cargo build --release 2> /dev/null || exit 1
cargo build --release --example toolbar_rects 2> /dev/null || exit 1
BIN=$ROOT/target/release/cosmic-ext-astrograph
RECTS=$ROOT/target/release/examples/toolbar_rects
nest() { "$ROOT/tools/nest.sh" "$@"; }
cleanup() { nest stop > /dev/null 2>&1; }
trap cleanup EXIT
cleanup
PRESTART="$ROOT/tools/vinput-up.sh \"\$V\" \"\$outer\" 1920 1080" nest start 1920x1080 || exit 1
send() { python3 -I - "$V/vinput.sock" "$@" << 'PY'
import socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); f = s.makefile("rw")
for c in sys.argv[2:]:
    f.write(c + "\n"); f.flush(); f.readline()
PY
}
for p in Dark Mode; do
  mkdir -p "$V/cfg/cosmic"
  [ -d "$HOME/.config/cosmic/com.system76.CosmicTheme.$p" ] && cp -r "$HOME/.config/cosmic/com.system76.CosmicTheme.$p" "$V/cfg/cosmic/"
done
printf true > "$V/cfg/cosmic/com.system76.CosmicTheme.Mode/v1/is_dark" 2> /dev/null
nest bg notes python3 -I "$ROOT/tools/demo-window.py"
nest bg svc "$BIN" serve
sleep 3
settings() { mkdir -p "$V/cfg/cosmic-ext-astrograph"; printf '%s' "$1" > "$V/cfg/cosmic-ext-astrograph/settings.ron"; }
client() { nest in "$BIN" "$@"; }
rect() { python3 -I - "$("$RECTS" 1920 1080 1 | grep "^$1 ")" << 'PY'
import sys
line = sys.argv[1].split()
x, y, w, h = (float(v) for v in line[1:5])
print(round(x + w / 2), round(y + h / 2))
PY
}
SCREEN=WINIT-0   # the name of the nested compositor's output
# Region: the remembered region is drawn and ready; the toolbar stays on screen.
settings "(keys_offer_answered: true, remember_selection: true, last_region: Some((screen: \"$SCREEN\", x: 700.0, y: 195.0, w: 520.0, h: 335.0, screen_size: (1920, 1080))))"
client region; sleep 1.5
send "move 1000 396" "wait 0.3" "move 1002 398"; sleep 0.6
nest shot "$OUT/region.png"
client cancel; sleep 1
# Window mode, pointer over the notes window.
settings '(keys_offer_answered: true)'
client window; sleep 1.5
send "move 900 400" "wait 0.3" "move 903 402"; sleep 0.6
nest shot "$OUT/window.png"
client cancel; sleep 1
# Options open.
settings '(keys_offer_answered: true, remember_selection: true, last_region: Some((screen: "'"$SCREEN"'", x: 700.0, y: 195.0, w: 520.0, h: 335.0, screen_size: (1920, 1080))))'
client region; sleep 1.5
read -r ox oy <<< "$(rect Options)"
send "move $ox $oy" "wait 0.3" "down" "up"; sleep 0.8
nest shot "$OUT/options.png"
client cancel; sleep 1
client quit
ls -l "$OUT"
