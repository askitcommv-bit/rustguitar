#!/bin/bash
# Universal macOS build of RustGuitar: Apple silicon + Intel, macOS 11+.
# Ad-hoc signed unless MACOS_SIGN_IDENTITY is set. Notarized when APPLE_ID,
# APPLE_TEAM_ID and APPLE_APP_PASSWORD are set.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
build=$(git rev-list --count HEAD 2>/dev/null || echo 0)
echo "RustGuitar ${version} (build ${build})"

export MACOSX_DEPLOYMENT_TARGET=11.0
rustup target add aarch64-apple-darwin x86_64-apple-darwin

# No local paths in the shipped binary (scripts/lib/local-paths.sh). Stripping the debug info also
# drops the linker's list of object-file paths, which no rustc flag rewrites.
. "$root/scripts/lib/local-paths.sh"
export_remap_rustflags "$root"
export CARGO_PROFILE_RELEASE_STRIP=debuginfo
cargo build --release --locked -p rustguitar --target aarch64-apple-darwin
cargo build --release --locked -p rustguitar --target x86_64-apple-darwin
unset CARGO_ENCODED_RUSTFLAGS CARGO_PROFILE_RELEASE_STRIP

app="dist/RustGuitar.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

lipo -create \
    target/aarch64-apple-darwin/release/rustguitar \
    target/x86_64-apple-darwin/release/rustguitar \
    -output "$app/Contents/MacOS/rustguitar"
chmod +x "$app/Contents/MacOS/rustguitar"
assert_no_local_paths "$app/Contents/MacOS/rustguitar" "$root"

sed -e "s/@VERSION@/${version}/g" -e "s/@BUILD@/${build}/g" \
    scripts/macos/Info.plist.in > "$app/Contents/Info.plist"
cp "scripts/macos/Read Me First.txt" "$app/Contents/Resources/Read Me First.txt"

iconset=$(mktemp -d)/AppIcon.iconset
mkdir -p "$iconset"
src="assets/icon/icon-512.png"
sips -z 16 16 "$src" --out "$iconset/icon_16x16.png" >/dev/null
sips -z 32 32 "$src" --out "$iconset/icon_16x16@2x.png" >/dev/null
sips -z 32 32 "$src" --out "$iconset/icon_32x32.png" >/dev/null
sips -z 64 64 "$src" --out "$iconset/icon_32x32@2x.png" >/dev/null
sips -z 128 128 "$src" --out "$iconset/icon_128x128.png" >/dev/null
sips -z 256 256 "$src" --out "$iconset/icon_128x128@2x.png" >/dev/null
sips -z 256 256 "$src" --out "$iconset/icon_256x256.png" >/dev/null
sips -z 512 512 "$src" --out "$iconset/icon_256x256@2x.png" >/dev/null
sips -z 512 512 "$src" --out "$iconset/icon_512x512.png" >/dev/null
cp "$src" "$iconset/icon_512x512@2x.png"
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"

sign() {
    if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
        codesign --force --options runtime --timestamp \
            --entitlements scripts/macos/entitlements.plist \
            --sign "$MACOS_SIGN_IDENTITY" "$1"
    else
        codesign --force --sign - "$1"
    fi
}
sign "$app"

mkdir -p dist
name="RustGuitar-v${version}-macOS"
rm -f "dist/${name}.zip" "dist/${name}.dmg" "dist/${name}.zip.sha256" "dist/${name}.dmg.sha256"

stage=$(mktemp -d)
cp -R "$app" "$stage/RustGuitar.app"
cp "scripts/macos/Read Me First.txt" "$stage/Read Me First.txt"

notarize() {
    local file="$1"
    if [ -z "${APPLE_ID:-}" ] || [ -z "${APPLE_TEAM_ID:-}" ] || [ -z "${APPLE_APP_PASSWORD:-}" ]; then
        return 0
    fi
    xcrun notarytool submit "$file" \
        --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD" \
        --wait
}

# Notarize the app zip first so stapler can staple the bundle, then pack the dmg.
ditto -c -k --keepParent "$app" "dist/${name}.zip"
notarize "dist/${name}.zip"
if [ -n "${APPLE_ID:-}" ]; then
    xcrun stapler staple "$app"
    rm -f "dist/${name}.zip"
    ditto -c -k --keepParent "$app" "dist/${name}.zip"
    rm -rf "$stage/RustGuitar.app"
    cp -R "$app" "$stage/RustGuitar.app"
fi

hdiutil create -volname RustGuitar -srcfolder "$stage" -ov -format UDZO "dist/${name}.dmg"
notarize "dist/${name}.dmg"
if [ -n "${APPLE_ID:-}" ]; then
    xcrun stapler staple "dist/${name}.dmg"
fi

shasum -a 256 "dist/${name}.zip" > "dist/${name}.zip.sha256"
shasum -a 256 "dist/${name}.dmg" > "dist/${name}.dmg.sha256"
echo "Wrote dist/${name}.zip and dist/${name}.dmg"
rm -rf "$stage"
