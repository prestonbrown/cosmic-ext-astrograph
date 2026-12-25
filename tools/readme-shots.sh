#!/bin/bash
# readme-shots.sh OUTDIR: every screenshot in docs/images, made again with one command: selection with the toolbar,
# window mode, options, the list of keys, thumbnail, pin, editor. The made-up desktop comes from tools/scene.py, on a
# 1280x800 screen at 200 %, cut to its subject and not scaled. PROFILE picks the made-up theme (default dark, see
# theme-profile.sh). Everything runs in a nested compositor or virtual desktop with scratch
# folders. Never touches the live desktop or reads the user's config.
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
OUT=$(realpath -m "${1:?output directory}")
export NEST=${NEST:-astroshots}
export VDESK_NAME=$NEST
V=${TMPDIR:-/tmp}/$NEST
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
fail() { echo "readme-shots: FAIL: $*" >&2; exit 1; }
for tool in vdesk cosmic-randr cosmic-bg magick python3 cargo; do command -v $tool > /dev/null || fail "$tool is not installed"; done
python3 -I -c 'import cairo, gi, numpy' || fail "python3-cairo, python3-gi and python3-numpy are needed for the scene"
mkdir -p "$OUT"
export COMP=${COMP:-$HOME/.local/bin/cosmic-comp}
cargo build --release 2> /dev/null || fail "build"
cargo build --release --example toolbar_rects 2> /dev/null || fail "build"
BIN=$ROOT/target/release/cosmic-ext-astrograph
RECTS=$ROOT/target/release/examples/toolbar_rects
nest() { "$ROOT/tools/nest.sh" "$@"; }
# picture NAME [CUT]: the screen, or the part CUT of it, as docs/images has it.
picture() {
  nest shot "$V/screen.png"
  magick "$V/screen.png" -crop "${2:-2240x1440+160+140}" +repage -strip -define png:compression-level=9 "$OUT/$1.png" || fail "$1"
}
cleanup() { nest stop > /dev/null 2>&1; }
trap cleanup EXIT
cleanup
PROFILE=${PROFILE:-dark}
W=1280 H=800 SCALE=2   # the screen in logical pixels
PRESTART="$ROOT/tools/vinput-up.sh \"\$V\" \"\$outer\" $W $H" nest start $((W * SCALE))x$((H * SCALE)) || fail "no nested compositor"
send() { python3 -I - "$V/vinput.sock" "$@" << 'PY'
import socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); f = s.makefile("rw")
for c in sys.argv[2:]:
    f.write(c + "\n"); f.flush(); f.readline()
PY
}
"$ROOT/tools/theme-profile.sh" "$V/cfg" "$PROFILE" || fail "no theme"
SCREEN=WINIT-0   # the name of the nested compositor's output
nest in cosmic-randr mode --scale $SCALE $SCREEN $((W * SCALE)) $((H * SCALE)) > /dev/null || fail "no scale"
python3 -I "$ROOT/tools/scene.py" wallpaper "$V/wallpaper.png" $((W * SCALE)) $((H * SCALE)) || fail "no wallpaper"
background=$V/cfg/cosmic/com.system76.CosmicBackground/v1
mkdir -p "$background"
echo true > "$background/same-on-all"
printf '(output: "all", source: Path("%s"), filter_by_theme: false, rotation_frequency: 300, filter_method: Lanczos, scaling_mode: Zoom, sampling_method: Alphanumeric)' \
  "$V/wallpaper.png" > "$background/all"
nest bg background cosmic-bg
sleep 2
# show map|list: that window of tools/scene.py alone, in the middle of the screen, once it is drawn.
show() {
  nest bg scene python3 -I "$ROOT/tools/scene.py" "$1"
  for _ in $(seq 200); do grep -q drawn "$V/scene.log" && break; sleep 0.1; done
  grep -q drawn "$V/scene.log" || fail "the $1 window did not appear"
  sleep 1.5
}
show map
nest bg svc "$BIN" serve
sleep 3
settings() { mkdir -p "$V/cfg/cosmic-ext-astrograph"; printf '%s' "$1" > "$V/cfg/cosmic-ext-astrograph/settings.ron"; }
client() { nest in "$BIN" "$@"; }
rect() { python3 -I - "$("$RECTS" $W $H $SCALE | grep "^$1 ")" << 'PY'
import sys
line = sys.argv[1].split()
x, y, w, h = (float(v) for v in line[1:5])
print(round(x + w / 2), round(y + h / 2))
PY
}
# The map without its frame, remembered as the last region, so it is drawn when a selection opens.
MAP_REGION="(keys_offer_answered: true, remember_selection: true, last_region: Some((screen: \"$SCREEN\", x: 552.0, y: 152.0, w: 502.0, h: 468.0, screen_size: ($W, $H))))"
# The center of button N (0 the top one) of the lowest card: 32 wide, 36 apart, in a 274 x 152 card 16 from the corner.
card_button() { echo $((W - 16 - 22)) $((H - 16 - 152 + 22 + 36 * $1)); }
settings "$MAP_REGION"
client region; sleep 1.5
send "move 800 470" "wait 0.3" "move 802 472"; sleep 0.6
picture region
client cancel; sleep 1
# Window mode, pointer over the window.
client window; sleep 1.5
send "move 600 300" "wait 0.3" "move 603 302"; sleep 0.6
picture window
client cancel; sleep 1
# Options open.
client region; sleep 1.5
send "move 800 470" "wait 0.3" "key o"; sleep 0.8
picture options
# The panel covers part of the map, right above the toolbar.
same=$(magick "$OUT/region.png" "$OUT/options.png" -crop 300x300+1000+700 +repage -metric AE -compare -format '%[distortion]' info:)
awk "BEGIN { exit !(${same:-0} > 0.1) }" || fail "the Options panel is not in the picture ($same)"
# The list of keys, opened from the keyboard.
send "key f1"; sleep 0.8
picture keys
client cancel; sleep 1
# The map window with a little of the desktop around it: the picture the editor opens.
settings "(keys_offer_answered: true, show_thumbnail: false, remember_selection: true, last_region: Some((screen: \"$SCREEN\", x: 194.0, y: 80.0, w: 892.0, h: 572.0, screen_size: ($W, $H))))"
client region; sleep 1.5
send "move 60 60" "key enter"; sleep 1.5
SOURCE=${TMPDIR:-/tmp}/$NEST-source.png
cp "$V"/home/Pictures/Screenshots/*.png "$SOURCE" || fail "no picture of the window"
# The map alone, taken with Enter and pinned in the middle of the screen.
settings "$MAP_REGION"
client region; sleep 1.5
send "key enter"; sleep 1.5
read -r bx by <<< "$(card_button 2)"
send "move $((bx - 2)) $by" "wait 0.3" "move $bx $by" "wait 0.2" "down" "up"; sleep 1
# The thumbnail of the window over the bare desktop, with the pointer on Copy text. The pin is left of the cut.
client window --active; sleep 1.2
read -r bx by <<< "$(card_button 1)"
send "move $((bx - 2)) $by" "wait 0.3" "move $bx $by"; sleep 0.3
kill "$(cat "$V/scene.pid")"; sleep 1
picture thumbnail 720x450+1840+1150
# The pin moved beside the packing list.
send "move 60 60"; sleep 6
show list
send "move 640 400" "wait 0.2" "down" "wait 0.1" "move 700 390" "wait 0.1" "move 836 366" "wait 0.2" "up" "move 60 60"; sleep 1
picture pin 1920x1220+320+150
client quit
sleep 1
cleanup
README_SOURCE=$SOURCE README_PROFILE=$PROFILE README_OUT=$OUT/editor.png \
  VDESK_NAME=${NEST}-editor "$ROOT/tools/editor-check.sh" readme || exit 1
rm -f "$SOURCE"
ls -l "$OUT"
