#!/usr/bin/env bash
# Builds RustGuitar on Linux and, if asked, installs it for you (no sudo needed).
#
#   scripts/build-linux.sh               check the system, then build target/release/rustguitar
#   scripts/build-linux.sh --install     build, then install into ~/.local: the program, a menu
#                                        entry with its icon, and "open with" for tab files
#   scripts/build-linux.sh --uninstall   remove what --install put there
#   scripts/build-linux.sh --check       only check the system (build tools, recommended extras)
#
#   --prefix DIR   install into DIR instead of ~/.local (e.g. --prefix /usr/local, run with sudo
#                  after building as yourself)
#   --no-build     install the program already built in target/release
#
# Building needs Rust 1.95 or newer (https://rustup.rs), a C compiler, pkg-config and the ALSA
# headers. When something is missing, the script says which packages to install.
set -euo pipefail

APP_ID=fun.askit.RustGuitar
MIN_RUST=1.95
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
PREFIX=""
mode=build
build=1

if [ -t 1 ]; then
    B=$'\e[1m' G=$'\e[32m' Y=$'\e[33m' R=$'\e[31m' D=$'\e[2m' N=$'\e[0m'
else
    B='' G='' Y='' R='' D='' N=''
fi
ok() { printf '  %s✓%s %s\n' "$G" "$N" "$*"; }
miss() { printf '  %s✗%s %s\n' "$R" "$N" "$*"; }
maybe() { printf '  %s•%s %s\n' "$Y" "$N" "$*"; }
step() { printf '\n%s%s%s\n' "$B" "$*" "$N"; }
die() { printf '\n%sError:%s %s\n' "$R" "$N" "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }
usage() { sed -n '2,17p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --install) mode=install ;;
        --uninstall) mode=uninstall ;;
        --check) mode=check ;;
        --no-build) build=0 ;;
        --prefix) shift; PREFIX=${1:?--prefix needs a folder} ;;
        --prefix=*) PREFIX=${1#--prefix=} ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; die "unknown option: $1" ;;
    esac
    shift
done
if [ -n "$PREFIX" ]; then
    case "$PREFIX" in /*) ;; *) die "--prefix must be an absolute folder (got \"$PREFIX\")" ;; esac
    BIN_DIR="$PREFIX/bin"
    SHARE="$PREFIX/share"
else
    # for you alone: where desktops look for your own apps (XDG_DATA_HOME when it's set)
    BIN_DIR="${HOME:?}/.local/bin"
    SHARE="${XDG_DATA_HOME:-$HOME/.local/share}"
fi
# the app keeps its settings and downloads here (eframe's data folder)
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/rustguitar"
VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' "$ROOT/Cargo.toml")

# ---------------------------------------------------------------- the system

# The package family, from /etc/os-release: its ID, else the first known name in ID_LIKE.
family() {
    local ids
    # shellcheck source=/dev/null
    ids=$( (. /etc/os-release 2>/dev/null && echo "${ID:-} ${ID_LIKE:-}") || true)
    for id in $ids; do
        case "$id" in
            debian | ubuntu) echo debian; return ;;
            fedora | rhel | centos) echo fedora; return ;;
            arch) echo arch; return ;;
            opensuse* | suse) echo suse; return ;;
            alpine) echo alpine; return ;;
            void) echo void; return ;;
        esac
    done
    echo unknown
}
FAMILY=$(family)

install_cmd() {
    case "$FAMILY" in
        debian) echo "sudo apt install $*" ;;
        fedora) echo "sudo dnf install $*" ;;
        arch) echo "sudo pacman -S --needed $*" ;;
        suse) echo "sudo zypper install $*" ;;
        alpine) echo "sudo apk add $*" ;;
        void) echo "sudo xbps-install $*" ;;
        *) echo "$*" ;;
    esac
}

# pkg <what>: this family's package name for something the build or the app uses.
pkg() {
    case "$FAMILY:$1" in
        debian:cc) echo build-essential ;;   fedora:cc) echo gcc ;;   arch:cc) echo base-devel ;;
        suse:cc) echo gcc ;;                alpine:cc) echo build-base ;; void:cc) echo base-devel ;;
        fedora:pkg-config) echo pkgconf-pkg-config ;; alpine:pkg-config) echo pkgconf ;;
        debian:alsa) echo libasound2-dev ;; fedora:alsa) echo alsa-lib-devel ;; arch:alsa) echo alsa-lib ;;
        suse:alsa) echo alsa-devel ;;       alpine:alsa) echo alsa-lib-dev ;; void:alsa) echo alsa-lib-devel ;;
        debian:music-font) echo fonts-noto-core ;; fedora:music-font) echo google-noto-music-fonts ;;
        arch:music-font) echo noto-fonts ;; *:music-font) echo gnu-free-fonts ;;
        fedora:ffmpeg) echo ffmpeg-free ;;
        *:dialogs) echo xdg-desktop-portal-gtk ;;
        *:*) echo "${1#*:}" ;;
    esac
}

rust_version() { rustc --version 2>/dev/null | sed -n 's/^rustc \([0-9]*\.[0-9]*\).*/\1/p'; }
version_at_least() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -t. -k1,1n -k2,2n | head -n1)" = "$2" ]; }

# Build tools: everything `cargo build` needs. Returns 1 when something is missing.
check_build() {
    local missing=() fine=0
    step "Build tools"
    if have cargo && have rustc; then
        local v
        v=$(rust_version)
        if [ -n "$v" ] && version_at_least "$v" "$MIN_RUST"; then
            ok "Rust $v"
        else
            miss "Rust ${v:-?} is too old: RustGuitar needs $MIN_RUST or newer"
            if have rustup; then echo "      update it with: rustup update stable"
            else echo "      distribution packages of Rust are often older: install it with rustup (https://rustup.rs)"; fi
            fine=1
        fi
    else
        miss "Rust (cargo) isn't installed"
        echo "      install it with rustup: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
        fine=1
    fi
    if have cc || have gcc || have clang; then ok "C compiler"; else miss "C compiler"; missing+=("$(pkg cc)"); fi
    if have pkg-config || have pkgconf; then
        ok "pkg-config"
        if pkg-config --exists alsa 2>/dev/null; then ok "ALSA headers (audio and MIDI)"; else miss "ALSA headers (audio and MIDI)"; missing+=("$(pkg alsa)"); fi
    else
        miss "pkg-config"; missing+=("$(pkg pkg-config)")
        miss "ALSA headers (can't check without pkg-config)"; missing+=("$(pkg alsa)")
    fi
    if [ ${#missing[@]} -gt 0 ]; then
        echo
        echo "  Install the missing build packages with:"
        echo "      $(install_cmd "${missing[@]}")"
        fine=1
    fi
    return $fine
}

# What the app uses at run time when it's there. Never fatal: the app says so itself too.
check_extras() {
    local missing=()
    step "Recommended (RustGuitar works without them, with less)"
    if have curl; then ok "curl: update check, SoundFont downloads, supporters' shout-outs"
    else maybe "curl: needed for the update check and SoundFont downloads"; missing+=(curl); fi
    if have xdg-open; then ok "xdg-open: links, and printing through your PDF viewer"
    else maybe "xdg-open: needed to open links and to print"; missing+=(xdg-utils); fi
    if have fc-list && [ -n "$(fc-list ':charset=1d11e' file 2>/dev/null)" ]; then ok "a music font: clefs and rests drawn with real glyphs"
    elif have fc-list; then maybe "a music font (Noto Music, FreeSerif): without one, clefs are letters and rests plain shapes"; missing+=("$(pkg music-font)")
    else maybe "fontconfig: to find a music font"; missing+=(fontconfig "$(pkg music-font)"); fi
    if have ffmpeg; then ok "FFmpeg: MP3, FLAC, AAC, OGG audio tracks and export"
    else maybe "FFmpeg: for MP3, FLAC, AAC and OGG audio tracks and export (WAV needs nothing)"; missing+=("$(pkg ffmpeg)"); fi
    if have zenity || [ -x /usr/libexec/xdg-desktop-portal ] || [ -x /usr/lib/xdg-desktop-portal ]; then ok "file dialogs (desktop portal or zenity)"
    else maybe "file dialogs: a desktop portal (GNOME, KDE) or zenity"; missing+=("$(pkg dialogs)"); fi
    if [ ${#missing[@]} -gt 0 ]; then
        echo
        if [ "$FAMILY" = unknown ]; then
            echo "  Packages to look for in your distribution: ${missing[*]}"
        else
            echo "  Install them with:"
            echo "      $(install_cmd "${missing[@]}")"
        fi
    fi
}

# ---------------------------------------------------------------- build and install

# Where cargo puts the build: target/, unless CARGO_TARGET_DIR or a cargo config says otherwise.
target_dir() {
    local dir=""
    if have cargo; then
        dir=$(cd "$ROOT" && cargo metadata --no-deps --format-version 1 2>/dev/null | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
    fi
    echo "${dir:-${CARGO_TARGET_DIR:-$ROOT/target}}"
}

do_build() {
    [ "$(id -u)" -eq 0 ] && die "don't build as root: build as yourself, then install with: sudo $0 --install --no-build --prefix /usr/local"
    check_build || die "install what's missing above, then run this again."
    check_extras
    step "Building RustGuitar $VERSION (release)"
    echo "  ${D}The release build optimises the whole program at once: it takes a few minutes.${N}"
    (cd "$ROOT" && cargo build --release --locked -p rustguitar)
    local exe
    exe="$(target_dir)/release/rustguitar"
    [ -x "$exe" ] || die "the build finished without $exe"
    ok "$exe ($(du -h "$exe" | cut -f1))"
}

# Copies `$1` to `$2`, creating its folder, with mode `$3`.
put() { install -D -m "$3" "$1" "$2"; }

do_install() {
    local exe
    exe="$(target_dir)/release/rustguitar"
    [ -x "$exe" ] || die "there is no build to install yet: run $0 --install (without --no-build)"
    step "Installing into $SHARE and $BIN_DIR"
    # the installed copy carries no debug line tables (the build in target/ keeps them)
    if have strip; then
        local tmp
        tmp=$(mktemp)
        strip -o "$tmp" "$exe"
        put "$tmp" "$BIN_DIR/rustguitar" 755
        rm -f "$tmp"
    else
        put "$exe" "$BIN_DIR/rustguitar" 755
    fi
    ok "program: $BIN_DIR/rustguitar ($(du -h "$BIN_DIR/rustguitar" | cut -f1))"

    # the menu entry runs this exact program, wherever it is
    local exec_path="$BIN_DIR/rustguitar" desktop
    case "$exec_path" in *[[:space:]]*) exec_path="\"$exec_path\"" ;; esac
    desktop=$(mktemp)
    while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in Exec=rustguitar*) line="Exec=$exec_path${line#Exec=rustguitar}" ;; esac
        printf '%s\n' "$line"
    done <"$ROOT/assets/linux/$APP_ID.desktop" >"$desktop"
    put "$desktop" "$SHARE/applications/$APP_ID.desktop" 644
    rm -f "$desktop"
    ok "menu entry: $SHARE/applications/$APP_ID.desktop"

    for size in 16 24 32 48 64 128 256 512; do
        put "$ROOT/assets/icon/icon-$size.png" "$SHARE/icons/hicolor/${size}x$size/apps/$APP_ID.png" 644
    done
    put "$ROOT/assets/icon/icon.svg" "$SHARE/icons/hicolor/scalable/apps/$APP_ID.svg" 644
    ok "icons: $SHARE/icons/hicolor/*/apps/$APP_ID.*"

    put "$ROOT/assets/linux/$APP_ID.xml" "$SHARE/mime/packages/$APP_ID.xml" 644
    ok "file types: .gp .gpx .gp3–.gp5 .tg .mid .rgproj"
    refresh
    echo
    echo "  ${B}Done.${N} Start RustGuitar from your applications menu, or run: rustguitar"
    case ":${PATH:-}:" in
        *":$BIN_DIR:"*) ;;
        *) echo "  ${Y}Note:${N} $BIN_DIR isn't on your PATH, so a terminal won't find \"rustguitar\" (the menu entry works)." ;;
    esac
    echo "  Settings and downloaded SoundFonts live in $DATA_DIR."
}

do_uninstall() {
    step "Removing RustGuitar from $SHARE and $BIN_DIR"
    rm -f "$BIN_DIR/rustguitar" "$SHARE/applications/$APP_ID.desktop" "$SHARE/mime/packages/$APP_ID.xml" \
        "$SHARE/icons/hicolor/scalable/apps/$APP_ID.svg"
    for size in 16 24 32 48 64 128 256 512; do
        rm -f "$SHARE/icons/hicolor/${size}x$size/apps/$APP_ID.png"
    done
    refresh
    ok "removed the program, its menu entry, icons and file types"
    echo "  Your settings and SoundFonts are still in $DATA_DIR: delete that folder to remove them too."
}

# Tell the desktop about the new menu entry, icons and file types (each tool is optional).
refresh() {
    if have update-mime-database && [ -d "$SHARE/mime/packages" ]; then update-mime-database "$SHARE/mime" >/dev/null 2>&1 || true; fi
    if have update-desktop-database; then update-desktop-database "$SHARE/applications" >/dev/null 2>&1 || true; fi
    if [ -d "$SHARE/icons/hicolor" ]; then
        touch "$SHARE/icons/hicolor" 2>/dev/null || true
        if have gtk-update-icon-cache && [ -f "$SHARE/icons/hicolor/index.theme" ]; then gtk-update-icon-cache -q "$SHARE/icons/hicolor" >/dev/null 2>&1 || true; fi
    fi
}

case "$mode" in
    check) check_build || true; check_extras ;;
    build) do_build ;;
    install) [ $build -eq 1 ] && do_build; do_install ;;
    uninstall) do_uninstall ;;
esac
