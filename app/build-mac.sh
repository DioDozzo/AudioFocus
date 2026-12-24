#!/bin/sh
# npm run build:mac: AudioFocus for Apple Silicon, signed with our certificate, as a disk image.
# With the key of the updates (in TAURI_SIGNING_PRIVATE_KEY: the file or what is in it; and its
# TAURI_SIGNING_PRIVATE_KEY_PASSWORD) also what the "Update" button downloads, and its signature
set -e
cd "$(dirname "$0")"
export APPLE_SIGNING_IDENTITY=AudioFocus
# The program keeps the paths of its source files, for its error messages: not the name of who builds it
export RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$HOME=~"
TARGET=aarch64-apple-darwin
mkdir -p "${CARGO_TARGET_DIR:-src-tauri/target}"
OUT="$(cd "${CARGO_TARGET_DIR:-src-tauri/target}" && pwd -P)/$TARGET/release/bundle"
DMG="$OUT/dmg/AudioFocus-mac-apple-silicon.dmg"
UPDATE="$OUT/macos/AudioFocus-mac-apple-silicon.app.tar.gz"

# The half-made image of a try that failed: it can still be mounted
clean_up() {
    hdiutil info | awk -v ours="$OUT/macos/rw." '
        /^image-path/ { found = index($0, ours) }
        /^\/dev\/disk[0-9]+[ \t]/ && found { print $1; found = 0 }
    ' | while read -r disk; do hdiutil detach "$disk" -force || true; done
    rm -f "$OUT"/macos/rw.*.dmg
}

# never leave an old one that looks like the new one
rm -f "$OUT"/dmg/*.dmg "$OUT"/macos/*.tar.gz "$OUT"/macos/*.tar.gz.sig
npx tauri build --target $TARGET --no-bundle

# macOS sometimes keeps the image busy for a moment, and Tauri gives up at once
try=1
until npx tauri bundle --target $TARGET --bundles dmg; do
    clean_up
    [ $try -lt 3 ] || exit 1
    try=$((try + 1))
    echo "The disk image failed: try $try of 3"
    sleep 5
done

mv "$OUT"/dmg/AudioFocus_*_aarch64.dmg "$DMG"
ls -lh "$DMG"

if [ -n "$TAURI_SIGNING_PRIVATE_KEY" ]; then
    npx tauri bundle --target $TARGET --bundles app --config '{"bundle":{"createUpdaterArtifacts":true}}'
    mv "$OUT/macos/AudioFocus.app.tar.gz" "$UPDATE"
    mv "$OUT/macos/AudioFocus.app.tar.gz.sig" "$UPDATE.sig"
    ls -lh "$UPDATE" "$UPDATE.sig"
fi
