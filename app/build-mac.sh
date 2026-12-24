#!/bin/sh
# npm run build:mac: AudioFocus for Apple Silicon, signed with our certificate, in a zip.
# A zip and not a disk image: macOS asks to confirm the app once, a disk image it asks twice (the image, then the app).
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
ZIP="$OUT/macos/AudioFocus-mac-apple-silicon.zip"
UPDATE="$OUT/macos/AudioFocus-mac-apple-silicon.app.tar.gz"

# never leave an old one that looks like the new one
rm -rf "$OUT"/dmg "$OUT"/macos/*.zip "$OUT"/macos/*.tar.gz "$OUT"/macos/*.tar.gz.sig
npx tauri build --target $TARGET --no-bundle

if [ -n "$TAURI_SIGNING_PRIVATE_KEY" ]; then
    npx tauri bundle --target $TARGET --bundles app --config '{"bundle":{"createUpdaterArtifacts":true}}'
    mv "$OUT/macos/AudioFocus.app.tar.gz" "$UPDATE"
    mv "$OUT/macos/AudioFocus.app.tar.gz.sig" "$UPDATE.sig"
    ls -lh "$UPDATE" "$UPDATE.sig"
else
    npx tauri bundle --target $TARGET --bundles app
fi

# as the Finder makes it: Safari and Archive Utility open it the same way
ditto -c -k --sequesterRsrc --keepParent "$OUT/macos/AudioFocus.app" "$ZIP"
ls -lh "$ZIP"
