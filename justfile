name := 'cosmic-ext-astrograph'
export APPID := 'io.github.prestonbrown.cosmic-ext-astrograph'

rootdir := ''
prefix := '/usr'

base-dir := absolute_path(clean(rootdir / prefix))

cargo-target-dir := env('CARGO_TARGET_DIR', 'target')
bin-src := cargo-target-dir / 'release' / name
bin-dst := base-dir / 'bin' / name
editor-src := cargo-target-dir / 'release' / (name + '-editor')
editor-dst := base-dir / 'bin' / (name + '-editor')

desktop-src := 'res' / (APPID + '.desktop')
desktop-dst := base-dir / 'share' / 'applications' / (APPID + '.desktop')
# The markup window: not in the app list, but offered by "Open with" for pictures.
editor-desktop-src := 'res' / (APPID + '.editor.desktop')
editor-desktop-dst := base-dir / 'share' / 'applications' / (APPID + '.editor.desktop')

# The resident service starts with the session, so the first capture key press is instant.
autostart-src := 'res' / (APPID + '.autostart.desktop')
autostart-dst := clean(rootdir / '/etc') / 'xdg' / 'autostart' / (APPID + '.desktop')

metainfo-src := 'res' / (APPID + '.metainfo.xml')
metainfo-dst := base-dir / 'share' / 'metainfo' / (APPID + '.metainfo.xml')

man-src := 'res' / name + '.1'
man-dst := base-dir / 'share' / 'man' / 'man1' / (name + '.1')
editor-man-src := 'res' / name + '-editor.1'
editor-man-dst := base-dir / 'share' / 'man' / 'man1' / (name + '-editor.1')

icon-src := 'res' / (APPID + '.svg')
icon-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'scalable' / 'apps' / (APPID + '.svg')
icon-symbolic-src := 'res' / (APPID + '-symbolic.svg')
icon-symbolic-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'symbolic' / 'apps' / (APPID + '-symbolic.svg')

default: build-release

clean:
    cargo clean

clean-vendor:
    rm -rf .cargo .cargo-vendor

# The editor is a package of its own, built apart so the service does not get libcosmic's feature choices.
build-debug *args:
    cargo build {{args}}
    cargo build -p cosmic-ext-astrograph-editor {{args}}

build-release *args: (build-debug '--release' args)

build-vendored *args: vendor (build-release '--frozen --offline' args)

test *args:
    cargo test --release --workspace {{args}}
    python3 -I tools/test_speed_parse.py

# The speed gate, in a nested compositor inside a private virtual desktop.
gate: build-release
    tools/speed-gate.sh

fmt:
    cargo fmt --check

# Rewrites THIRD-PARTY-LICENSES.md and fails if a crate's license does not fit GPL-3.0-or-later.
third-party:
    scripts/gen-third-party.py > THIRD-PARTY-LICENSES.md

install:
    install -Dm0755 {{bin-src}} {{bin-dst}}
    install -Dm0755 {{editor-src}} {{editor-dst}}
    install -Dm0644 {{editor-desktop-src}} {{editor-desktop-dst}}
    install -Dm0644 {{desktop-src}} {{desktop-dst}}
    install -Dm0644 {{metainfo-src}} {{metainfo-dst}}
    install -Dm0644 {{man-src}} {{man-dst}}
    install -Dm0644 {{editor-man-src}} {{editor-man-dst}}
    install -Dm0644 {{autostart-src}} {{autostart-dst}}
    install -Dm0644 {{icon-src}} {{icon-dst}}
    install -Dm0644 {{icon-symbolic-src}} {{icon-symbolic-dst}}

uninstall:
    rm -f {{bin-dst}} {{editor-dst}} {{editor-desktop-dst}} {{desktop-dst}} {{metainfo-dst}} {{man-dst}} {{editor-man-dst}} {{autostart-dst}} {{icon-dst}} {{icon-symbolic-dst}}

vendor:
    #!/usr/bin/env bash
    set -euxo pipefail
    rm -rf .cargo .cargo-vendor
    mkdir -p .cargo
    cargo vendor --locked .cargo-vendor > .cargo/config.toml

# Builds the .deb via dpkg-buildpackage (runs `just install` through debian/rules)
package:
    #!/usr/bin/env bash
    set -euxo pipefail
    version="$(dpkg-parsechangelog -S Version)"
    arch="$(dpkg-architecture -q DEB_HOST_ARCH)"
    deb="../{{name}}_${version}_${arch}.deb"
    rm -f "${deb}"
    # The vendored sources would redirect every later cargo build in this checkout.
    trap 'rm -rf .cargo .cargo-vendor' EXIT
    dpkg-buildpackage -us -uc -b
    ls -lh "${deb}"
    echo "built ${deb}"
