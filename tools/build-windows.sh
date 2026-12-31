#!/bin/sh
# Builds the Windows app on Linux, without this computer's folder names inside it.
# Needs the x86_64-pc-windows-gnu Rust target and MinGW.
set -eu
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnu
cargo_home=${CARGO_HOME:-$HOME/.cargo}
sep=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build${sep}--remap-path-prefix=$(rustc --print sysroot)=/rust${sep}--remap-path-prefix=$cargo_home=/cargo${sep}--remap-path-prefix=$PWD=/mapmule"
export CFLAGS_x86_64_pc_windows_gnu="-ffile-prefix-map=$cargo_home=/cargo -ffile-prefix-map=$PWD=/mapmule -ffile-prefix-map=$HOME=/build"
export CXXFLAGS_x86_64_pc_windows_gnu="$CFLAGS_x86_64_pc_windows_gnu"
# Its own folder, because other flags would rebuild everything each time.
export CARGO_TARGET_DIR="$PWD/target/release-windows"
cargo build --release --locked -p mapmule --features tauri/custom-protocol --target "$target"
exe="$CARGO_TARGET_DIR/$target/release/mapmule.exe"
if grep -a -q -F -e "$HOME" -e "$(id -un)" "$exe"; then
    echo "The app still contains this computer's folder or account name. Do not share it." >&2
    exit 1
fi
echo "$exe"
