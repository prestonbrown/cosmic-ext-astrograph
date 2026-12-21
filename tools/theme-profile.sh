#!/bin/bash
# theme-profile.sh CONFIG_HOME PROFILE: writes a made-up COSMIC theme into CONFIG_HOME/cosmic, in the v2 format
# cosmic-settings writes. PROFILE is dark, light, orange, square, round, spacious or hc. Never reads the real config.
set -eu
cfg=${1:?config home}
profile=${2:?profile}
dir=$cfg/cosmic
mode=Dark
dark=true
accent='#A1C0EB'
bg='#1B1B1B'
on='#E7E7E7'
radii=16
density=Standard
high_contrast=false
case $profile in
dark) ;;
light) mode=Light dark=false accent='#00496D' bg='#EFEFEF' on='#1B1B1B' ;;
orange) accent='#FF7A00' ;;
square) radii=2 ;;
round) radii=32 ;;
spacious) density=Spacious ;;
hc) bg='#000000' on='#FFFFFF' accent='#62C0FF' high_contrast=true ;;
*) echo "unknown profile $profile" >&2; exit 2 ;;
esac
w() { mkdir -p "$(dirname "$dir/$1")"; cat > "$dir/$1"; }
r() { echo "(${1}.0, ${1}.0, ${1}.0, ${1}.0)"; }
rm -rf "$dir/com.system76.CosmicTheme.Dark" "$dir/com.system76.CosmicTheme.Light"
printf '%s' "$dark" | w com.system76.CosmicTheme.Mode/v1/is_dark
printf '%s' "$density" | w com.system76.CosmicTk/v1/interface_density
echo '(family: "Open Sans", weight: Normal, stretch: Normal, style: Normal)' | w com.system76.CosmicTk/v1/interface_font
t=com.system76.CosmicTheme.$mode/v2
printf '%s' "$high_contrast" | w $t/is_high_contrast
printf '%s' "$dark" | w $t/is_dark
w $t/accent << ACC
(
    base: "$accent",
    hover: "$accent",
    pressed: "$accent",
    selected: "$accent",
    selected_text: "$accent",
    focus: "$accent",
    divider: "#000000FF",
    on: "#000000FF",
    disabled: "$accent",
    on_disabled: "#000000FF",
    border: "$accent",
    disabled_border: "${accent}80",
)
ACC
w $t/background << BG
(
    base: "${bg}FF",
    component: (
        base: "#2E2E2EFF",
        hover: "#434343FF",
        pressed: "#585858FF",
        selected: "#434343FF",
        selected_text: "$accent",
        focus: "$accent",
        divider: "#C0C0C033",
        on: "#C0C0C0FF",
        disabled: "#2E2E2E80",
        on_disabled: "#C0C0C0A6",
        border: "#BEBEBEFF",
        disabled_border: "#BEBEBE80",
    ),
    divider: "#444444FF",
    on: "${on}FF",
    small_widget: "#27272740",
)
BG
w $t/corner_radii << RAD
(
    radius_0: (0.0, 0.0, 0.0, 0.0),
    radius_xs: $(r $((radii / 4 > 2 ? radii / 4 : 2))),
    radius_s: $(r $((radii / 2 > 2 ? radii / 2 : 2))),
    radius_m: $(r $radii),
    radius_l: $(r $((radii * 2))),
    radius_xl: $(r $((radii * 10))),
)
RAD
