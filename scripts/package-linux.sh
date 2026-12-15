#!/usr/bin/env bash
# Packages a portable Linux x86_64 release tarball of RustGuitar with a
# one-command desktop installer, icons, MIME types and SHA-256 checksum.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n 1)
arch=$(uname -m)
build=$(git rev-list --count HEAD 2>/dev/null || echo 0)
echo "RustGuitar ${version} (build ${build}, linux-${arch})"

# No local paths in the shipped binary (scripts/lib/local-paths.sh); checked after strip.
. "$root/scripts/lib/local-paths.sh"
(export_remap_rustflags "$root" && cargo build --release --locked -p rustguitar)

exe="${CARGO_TARGET_DIR:-target}/release/rustguitar"
[ -x "$exe" ] || { echo "Missing $exe" >&2; exit 1; }

name="RustGuitar-v${version}-linux-${arch}"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

pkg="$stage/$name"
mkdir -p "$pkg/assets/linux" "$pkg/assets/icon"

if command -v strip >/dev/null 2>&1; then
    strip -o "$pkg/rustguitar" "$exe"
else
    cp "$exe" "$pkg/rustguitar"
fi
chmod 755 "$pkg/rustguitar"
assert_no_local_paths "$pkg/rustguitar" "$root"

cp assets/linux/fun.askit.RustGuitar.desktop "$pkg/assets/linux/"
cp assets/linux/fun.askit.RustGuitar.xml "$pkg/assets/linux/"
cp assets/icon/icon.svg "$pkg/assets/icon/"
for size in 16 24 32 48 64 128 256 512; do
    cp "assets/icon/icon-${size}.png" "$pkg/assets/icon/"
done
cp LICENSE "$pkg/"

cat > "$pkg/install.sh" <<'EOF'
#!/usr/bin/env bash
# Install this prebuilt RustGuitar into ~/.local (or --prefix DIR), no sudo needed.
set -euo pipefail
APP_ID=fun.askit.RustGuitar
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
PREFIX=""
if [ "${1:-}" = "--prefix" ]; then PREFIX=${2:?--prefix needs a directory}; fi
if [ -n "$PREFIX" ]; then
    BIN_DIR="$PREFIX/bin"
    SHARE="$PREFIX/share"
else
    BIN_DIR="${HOME:?}/.local/bin"
    SHARE="${XDG_DATA_HOME:-$HOME/.local/share}"
fi
install -D -m 755 "$HERE/rustguitar" "$BIN_DIR/rustguitar"
desktop=$(mktemp)
trap 'rm -f "$desktop"' EXIT
sed "s|^Exec=rustguitar|Exec=$BIN_DIR/rustguitar|" "$HERE/assets/linux/$APP_ID.desktop" > "$desktop"
install -D -m 644 "$desktop" "$SHARE/applications/$APP_ID.desktop"
for size in 16 24 32 48 64 128 256 512; do
    install -D -m 644 "$HERE/assets/icon/icon-${size}.png" "$SHARE/icons/hicolor/${size}x${size}/apps/$APP_ID.png"
done
install -D -m 644 "$HERE/assets/icon/icon.svg" "$SHARE/icons/hicolor/scalable/apps/$APP_ID.svg"
install -D -m 644 "$HERE/assets/linux/$APP_ID.xml" "$SHARE/mime/packages/$APP_ID.xml"
command -v update-mime-database >/dev/null 2>&1 && update-mime-database "$SHARE/mime" >/dev/null 2>&1 || true
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$SHARE/applications" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q "$SHARE/icons/hicolor" >/dev/null 2>&1 || true
echo "Installed RustGuitar to $BIN_DIR/rustguitar"
EOF
chmod 755 "$pkg/install.sh"

mkdir -p dist
out="dist/${name}.tar.gz"
rm -f "$out" "${out}.sha256"
tar -C "$stage" -czf "$out" "$name"
(cd dist && sha256sum "${name}.tar.gz" > "${name}.tar.gz.sha256")
echo "Wrote $out ($(du -h "$out" | cut -f1)) and ${out}.sha256"
