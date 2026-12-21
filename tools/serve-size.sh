#!/bin/bash
# serve-size.sh BINARY...: for each program, its stripped size, the time until the service answers on its socket and
# its resident memory after 3 idle seconds. Runs the service on a scratch socket with no display and no real state.
set -u
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
for bin in "$@"; do
    d=$(mktemp -d "${TMPDIR:-/var/tmp}/serve-size.XXXXXX")
    export ASTROGRAPH_NO_KEYS_OFFER=1 ASTROGRAPH_SOCKET=$d/sock XDG_RUNTIME_DIR=$d XDG_STATE_HOME=$d/state XDG_CONFIG_HOME=$d/config HOME=$d
    strip -o "$d/stripped" "$bin"
    size=$(stat -c %s "$d/stripped")
    t0=$(date +%s%N)
    "$bin" serve > "$d/out" 2>&1 &
    pid=$!
    until [ -S "$d/sock" ] || ! kill -0 $pid 2> /dev/null; do sleep 0.005; done
    t1=$(date +%s%N)
    sleep 3
    rss=$(awk '/^VmRSS/ {print $2}' /proc/$pid/status 2> /dev/null)
    kill $pid 2> /dev/null
    wait $pid 2> /dev/null
    echo "$bin: stripped $((size / 1024)) KiB, socket after $(((t1 - t0) / 1000000)) ms, idle RSS ${rss:-gone} KiB"
    rm -rf "$d"
done
