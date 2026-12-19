# Astrograph

Screenshots, markup and later screen recording for the COSMIC desktop, in Rust. One resident service that a tiny
client talks to over a Unix socket.

- `docs/DESIGN.md`: what it does and why. `docs/PLAN.md`: work items, their state, interfaces between modules and
  hand-written test values. Update PLAN.md when an item lands.
- Prototypes with measurements: `~/Code/astrograph-spike-overlay` and `~/Code/astrograph-spike-record`
  (`REPORT.md` in each). Take ideas from them; their code is not production quality.

## Build and check

```sh
cargo build --release
cargo test --workspace
cargo fmt --check
cargo clippy --workspace --all-targets   # no new warnings
```

`tools/nest.sh` runs a nested cosmic-comp inside vdesk for tests that need COSMIC's own protocols. Its nested output
is upside down (transform 6); real screens are not.

## Rules

- **Never open a window, send keys or take screenshots on the live desktop.** Use vdesk or `tools/nest.sh`. Run
  everything else with `WAYLAND_DISPLAY`, `DISPLAY` and `DBUS_SESSION_BUS_ADDRESS` unset. Never `ydotool`.
- Tests never read or write the real `~/.config`, `~/Pictures` or clipboard. Use scratch `XDG_*` folders.
- Never start a plain `dbus-run-session`: it can unmount the Flatpak document folder of the live session. Go through
  vdesk, which uses a bus that cannot start services.
- Logs carry timestamps, and hold sizes, timings and errors. Never window titles, file contents or recognized text.
- Expected values in tests are written by hand, never computed by the code under test.
- Comments say what the code does now, not its history. American spelling.

## Git

Local repository, no remote. Work items go in `.worktrees/<name>` on their own branch and are merged to `main` after
review. Stage explicit paths. `*-REPORT.md` files stay untracked.
