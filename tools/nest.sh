#!/bin/bash
# nest.sh start WxH | in CMD... | bg NAME CMD... | pointer | keys | shot FILE | stop
# cosmic-comp nested in a private vdesk. `in` and `bg` run inside the nested compositor; `pointer`, `keys` and
# `shot` act on the vdesk around it. Never uses the live session's sockets.
set -u
HERE=$(cd "$(dirname "$0")"; pwd)
export VDESK_NAME=${NEST:-astrograph-test}
V=${TMPDIR:-/tmp}/$VDESK_NAME
LIVE=${XDG_RUNTIME_DIR}/${WAYLAND_DISPLAY:-wayland-1}
inner() { env -i HOME=$V/home USER=$USER PATH=$HERE/target/release:/usr/bin:/bin LANG=en_US.UTF-8 XDG_RUNTIME_DIR=$V/run WAYLAND_DISPLAY=$(cat $V/wl) DBUS_SESSION_BUS_ADDRESS="$(cat $V/bus)" DBUS_SYSTEM_BUS_ADDRESS=unix:path=$V/none XDG_CONFIG_HOME=$V/cfg XDG_STATE_HOME=$V/state XDG_CACHE_HOME=$V/cache XDG_DATA_HOME=$V/data XDG_DATA_DIRS=/usr/share XDG_CURRENT_DESKTOP=COSMIC SPIKE_SOCKET=$V/sock ${EXTRA:-} "$@"; }
inner_exec() { exec env -i HOME=$V/home USER=$USER PATH=$HERE/target/release:/usr/bin:/bin LANG=en_US.UTF-8 XDG_RUNTIME_DIR=$V/run WAYLAND_DISPLAY=$(cat $V/wl) DBUS_SESSION_BUS_ADDRESS="$(cat $V/bus)" DBUS_SYSTEM_BUS_ADDRESS=unix:path=$V/none XDG_CONFIG_HOME=$V/cfg XDG_STATE_HOME=$V/state XDG_CACHE_HOME=$V/cache XDG_DATA_HOME=$V/data XDG_DATA_DIRS=/usr/share XDG_CURRENT_DESKTOP=COSMIC SPIKE_SOCKET=$V/sock ${EXTRA:-} "$@"; }
c=$1; shift
case $c in
start)
  rm -rf "$V"; mkdir -p $V/{run,cfg,state,cache,data,home/docs}; chmod 700 $V/run; echo one > $V/home/docs/one.txt; echo two > $V/home/docs/two.txt
  D=$V/cfg/cosmic/com.system76.CosmicSettings.Shortcuts/v1; mkdir -p $D
  echo "{ (modifiers: [Super, Shift], key: \"s\"): Spawn(\"$HERE/ask.sh $V/sock show ${MODE:-sub}\") }" > $D/custom
  vdesk start $1 || exit 1
  outer=$(vdesk sh sh -c 'echo $XDG_RUNTIME_DIR/$WAYLAND_DISPLAY'); [ "$outer" = "$LIVE" ] && exit 9
  echo $outer > $V/outer; vdesk sh sh -c 'echo $DBUS_SESSION_BUS_ADDRESS' > $V/bus
  [ -n "${PRESTART:-}" ] && { eval "$PRESTART" || exit 1; }
  env -i HOME=$V/home USER=$USER PATH=$HERE:/usr/bin:/bin LANG=en_US.UTF-8 XDG_RUNTIME_DIR=$V/run WAYLAND_DISPLAY=$outer COSMIC_BACKEND=winit RUST_LOG=warn XDG_CONFIG_HOME=$V/cfg XDG_STATE_HOME=$V/state XDG_CACHE_HOME=$V/cache XDG_DATA_HOME=$V/data DBUS_SESSION_BUS_ADDRESS="$(cat $V/bus)" DBUS_SYSTEM_BUS_ADDRESS=unix:path=$V/none setsid ${COMP:-$HOME/.local/bin/cosmic-comp} > $V/comp.log 2>&1 & echo $! >> $V/pids
  for _ in $(seq 60); do W=$(ls $V/run | grep -E '^wayland-[0-9]+$' | head -1); [ -n "$W" ] && break; sleep .1; done
  echo $W > $V/wl; sleep 1.5; echo "nested $W in $outer";;
in) inner "$@";;
bg) n=$1; shift; (inner_exec "$@" > $V/$n.log 2>&1 < /dev/null) & echo $! >> $V/pids; echo $! > $V/$n.pid;;
pointer) s=${SIZE:?}; vdesk sh $HERE/target/release/spike-tool pointer ${s%x*} ${s#*x};;
keys) LIVE=$LIVE KEYS_VDESK=vdesk python3 $HERE/keys.py $(cat $V/outer);;
shot) vdesk shot "$1";;
dir) echo $V;;
stop) for p in $(tac $V/pids 2>/dev/null); do kill $p 2>/dev/null; done; sleep .5; vdesk stop;;
esac
