"""Sends vinput.py commands to its listen socket: usage vinput-send.py SOCKET < commands (one per line).

Each command is answered with "done"; a line that is not answered in 10 seconds fails the run.
"""
import socket
import sys

s = socket.socket(socket.AF_UNIX)
s.settimeout(10)
s.connect(sys.argv[1])
f = s.makefile("rw")
for line in sys.stdin:
    line = line.strip()
    if not line or line.startswith("#"):
        continue
    f.write(line + "\n")
    f.flush()
    answer = f.readline().strip()
    if answer != "done":
        sys.exit(f"vinput-send: {line!r} answered {answer!r}")
