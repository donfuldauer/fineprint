#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
#
# Builds the app for this computer into build/<system>/.
#   tools/build.sh             everything: card data, extension, import, export
#   tools/build.sh --prepare   only what the editor needs: card data, debug extension, import
# Needs Rust, Node.js 22, and Godot 4.7.2 as `godot` or in $GODOT with its export templates.
set -euo pipefail
cd "$(dirname "$0")/.."
godot="${GODOT:-godot}"

case "${1:-}" in
  "" | --prepare) ;;
  *) echo "Usage: tools/build.sh [--prepare]" >&2; exit 2 ;;
esac
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) preset=Linux out=build/linux/lumen.x86_64 ;;
  Darwin-*) preset=macOS out=build/macos/Lumen.zip ;;
  *) echo "No export preset for this system. On Windows use tools/build.ps1." >&2; exit 2 ;;
esac
step() { printf '\n== %s\n' "$*"; }

step "Card data"
node ../lumen/tools/data.mjs
node tools/sync.mjs

step "Extension"
# The editor loads the debug library, exported apps the release library.
(cd rust && cargo build --locked)

step "Import"
# The first pass on a fresh checkout finds the classes, the second one can use them.
if [ ! -d .godot ]; then
  echo "Importing for the first time. This takes minutes."
  "$godot" --headless --path . --import > /dev/null 2>&1 || true
fi
"$godot" --headless --path . --import
if [ "${1:-}" = --prepare ]; then exit; fi

step "Export for $preset"
if [ "$preset" = macOS ]; then
  # One app for Apple and Intel processors, like the export template.
  (
    cd rust
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --locked --release --target aarch64-apple-darwin --target x86_64-apple-darwin
    mkdir -p target/release
    lipo -create -output target/release/liblumen_godot.dylib \
      target/{aarch64,x86_64}-apple-darwin/release/liblumen_godot.dylib
  )
else
  (cd rust && cargo build --locked --release)
fi
# Godot reuses baked shaders from here, also after a setting changed that they depend on.
rm -rf .godot/exported "$(dirname "$out")"
mkdir -p "$(dirname "$out")"
# Godot only bakes the shaders into the app when it has a screen. Without them the app works too, but
# its first start takes longer.
bare() {
  echo "Without a screen: the shaders stay unbaked."
  "$godot" --headless --path . --export-release "$preset" "$out"
}
if [ "$preset" = Linux ] && [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
  bare
else
  # With a screen Godot also writes project.godot anew, without its comments.
  kept="$(mktemp)"
  cp project.godot "$kept"
  trap 'cat "$kept" > project.godot; rm -f "$kept"' EXIT
  shown=("$godot" --audio-driver Dummy --path . --export-release "$preset" "$out")
  if [ -n "${CI:-}" ]; then
    # Its graphics are virtual, and nobody would close a window that hangs. macOS has no `timeout`.
    if ! perl -e 'alarm shift; exec @ARGV' 1500 "${shown[@]}" || [ ! -s "$out" ]; then bare; fi
  else
    "${shown[@]}"
  fi
fi
# Godot may end with success although the export failed.
[ -s "$out" ] || { echo "Godot wrote no app." >&2; exit 1; }
# Without baked shaders the folder doesn't exist.
mkdir -p .godot/exported
baked="$(find .godot/exported -path '*/shader_baker/*' -name '*.cache' 2> /dev/null | wc -l)"
printf '\nBuilt %s with %d files of baked shaders\n' "$out" "$baked"
