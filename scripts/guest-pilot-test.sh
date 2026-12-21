#!/bin/sh
# Test-only. These sources are copied from a sealed, read-only overlay into
# the private disk of a networkless x86 guest with no mounts from the host.
set -eu
test "$(id -u)" = 1000
test ! -e /sys/class/net/eth0
test -f /opt/tools/cargo/pilot.json
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
export CARGO_TARGET_DIR=/work/.home/target CARGO_BUILD_JOBS=2
cp -R /pilot/game.shared /pilot/game.godot /work/
cd /work/game.shared
status=0
echo "Starting the pinned shared library tests"
set -- src/rust/*-core/Cargo.toml
test "$#" = 1 && test -f "$1" || exit 1
cargo test --no-fail-fast --locked --offline --manifest-path "$1" --quiet || status=1
echo "Testing Studio's MCP server"
cargo test --no-fail-fast --locked --offline --manifest-path viewer/mcp/Cargo.toml --quiet || status=1
echo "Checking the licensed Studio exporter"
cargo test --no-fail-fast --locked --offline --manifest-path viewer/rust/export/Cargo.toml --quiet || status=1
echo "Testing the game regression runner"
cargo test --no-fail-fast --locked --offline --manifest-path ../game.godot/rust/regression/Cargo.toml --quiet || status=1
if test "$status" = 0; then echo 'Game pilot source checks passed'; fi
if test -f /sbin/probe-studio.py; then
    echo "Building the pinned x86-64 Studio library, exporter and MCP server"
    # The largest generated binding crate needs a full CPU and memory budget.
    export CARGO_BUILD_JOBS=1
    cargo run --locked --offline --manifest-path viewer/rust/build/Cargo.toml
    set -- viewer/native/bin/linux-x86_64/lib*_studio.so
    test "$#" = 1 && test -s "$1" || exit 1
    godot --headless --import --path viewer --audio-driver Dummy
    echo "Launching the native Studio app in a private display"
    python3 /sbin/probe-studio.py
fi
exit "$status"
