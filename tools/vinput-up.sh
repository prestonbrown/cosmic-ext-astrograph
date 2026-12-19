#!/bin/bash
# vinput-up.sh STATE_DIR OUTER_SOCKET W H: starts the synthetic-input daemon for a nested compositor and waits
# until its socket exists. Its pid goes into STATE_DIR/pids, so nest.sh stop ends it.
set -u
V=$1; OUTER=$2; W=$3; H=$4
HERE=$(cd "$(dirname "$0")"; pwd)
rm -f "$V/vinput.sock"
setsid python3 -I "$HERE/vinput.py" "$OUTER" "$W" "$H" --listen "$V/vinput.sock" > "$V/vinput.log" 2>&1 < /dev/null &
echo $! >> "$V/pids"
for _ in $(seq 50); do [ -S "$V/vinput.sock" ] && exit 0; sleep 0.1; done
echo "vinput did not start: $(cat "$V/vinput.log")" >&2
exit 1
