#!/bin/bash
# theme-profile.sh CONFIG_HOME PROFILE: writes a made-up COSMIC theme into CONFIG_HOME/cosmic, in the files and
# format cosmic-settings writes (crates/editor/examples/theme_profile.rs). PROFILE is dark, light, orange (accent
# #FF7A00), square, round, spacious or hc (high contrast). Never reads the real config.
set -eu
cd "$(dirname "$0")/.." || exit 1
cfg=${1:?config home}
profile=${2:?profile}
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
mkdir -p "$cfg"
rm -rf "$cfg"/cosmic/com.system76.CosmicTheme.* "$cfg"/cosmic/com.system76.CosmicTk
# THEME_PROFILE_BIN names an already built example, for a checkout that does not have it.
bin=${THEME_PROFILE_BIN:-target/release/examples/theme_profile}
[ -n "${THEME_PROFILE_BIN:-}" ] || cargo build --release -p cosmic-ext-astrograph-editor --example theme_profile 2> /dev/null || exit 1
exec "$bin" "$(cd "$cfg" && pwd)" "$profile"
