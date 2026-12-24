#!/bin/sh
# npm run build:windows: the installer of AudioFocus for Windows. The one you download is made on Windows, by
# GitHub (release.yml), the way Tauri supports; made on the Mac, with MinGW, it's for our own tests.
# With the key of the updates (see build-mac.sh) also its signature: the "Update" button downloads the
# same installer
set -e
cd "$(dirname "$0")"
export LC_ALL=en_US.UTF-8
# The program keeps the paths of its source files, for its error messages: not the name of who builds it
case "$(uname -s)" in
    MINGW* | MSYS*) TARGET=x86_64-pc-windows-msvc; HOME_FOLDER="$(cygpath -w "$HOME")" ;;
    *) TARGET=x86_64-pc-windows-gnu; HOME_FOLDER="$HOME" ;;
esac
export RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$HOME_FOLDER=~"
set -- --target $TARGET --bundles nsis "$@"
if [ -n "$TAURI_SIGNING_PRIVATE_KEY" ]; then
    set -- "$@" --config '{"bundle":{"createUpdaterArtifacts":true}}'
fi
npx tauri build "$@"
