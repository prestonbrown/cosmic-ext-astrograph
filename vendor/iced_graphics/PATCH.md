# iced_graphics patch

Notice: upstream iced_graphics 0.14 with one change in `src/damage.rs`: damage regions whose union adds little uncovered area are merged, so the software renderer draws fewer regions. A lint allowance in `src/lib.rs` and the manifest are adjusted so it builds outside libcosmic's workspace.

Source: `iced/graphics` of github.com/pop-os/libcosmic at the revision pinned in the root `Cargo.toml`.

Changes:

- `src/damage.rs`: `group` ends with `merge_close`, which keeps merging any two damage regions whose union adds at
  most `AREA_THRESHOLD` of uncovered area. Upstream merges only neighbors in distance order, so a scrolling list of
  rows leaves hundreds of separate regions and the software renderer pays a fixed cost for each.
- `src/lib.rs`: `#![allow(unused_imports)]`, since two imports are unused with the features the app builds with.
- `Cargo.toml`: the workspace inheritance is written out so the crate builds outside libcosmic's workspace.

Effect, measured in another COSMIC app (5,000 contacts scrolling in the software renderer), p95 work per frame:
scale 1 16.2 ms to 5.2 ms, scale 2 52.9 ms to 15.2 ms.

Drop this folder and the `[patch]` entry in the root `Cargo.toml` when the pinned libcosmic carries the same fix.
