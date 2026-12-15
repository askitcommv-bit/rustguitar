# Keeps the builder's own folders out of shipped binaries: scanners pull paths like
# /mnt/c/AIdev/... out of published files and request them from our servers.
# Source it from a package script:  . "$root/scripts/lib/local-paths.sh"
# PowerShell twin for the Windows and Android scripts: LocalPaths.ps1. Bash 3.2 safe (macOS).

# The folders whose names must not ship: the workspace, the cargo home (downloaded crates),
# a target directory kept elsewhere, and the user's home.
local_folders() { # $1 = workspace root
    printf '%s\n' "$1" "${CARGO_HOME:-$HOME/.cargo}" "${CARGO_TARGET_DIR:-}" "$HOME" | awk 'NF && !seen[$0]++'
}

# Adds to CARGO_ENCODED_RUSTFLAGS the rustc flags that rewrite source paths (panic locations,
# build-script OUT_DIR includes) to neutral prefixes; the standard library is already
# /rustc/<hash>. Flags already in RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS are kept.
export_remap_rustflags() { # $1 = workspace root
    local sep=$'\x1f' flags
    flags="--remap-path-prefix=$1=rustguitar${sep}--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"
    if [ -n "${CARGO_TARGET_DIR:-}" ]; then
        flags="$flags${sep}--remap-path-prefix=$CARGO_TARGET_DIR=target"
    fi
    local existing=${CARGO_ENCODED_RUSTFLAGS:-}
    if [ -z "$existing" ] && [ -n "${RUSTFLAGS:-}" ]; then
        existing=$(printf '%s' "$RUSTFLAGS" | tr -s ' ' "$sep")
    fi
    export CARGO_ENCODED_RUSTFLAGS="${existing:+$existing$sep}$flags"
}

# Fails (status 1) when $1 holds any local folder.
assert_no_local_paths() { # $1 = file, $2 = workspace root
    local dir leaks=""
    while IFS= read -r dir; do
        if LC_ALL=C grep -aqiF -- "$dir" "$1"; then leaks="$leaks $dir"; fi
    done < <(local_folders "$2")
    if [ -n "$leaks" ]; then
        echo "$1 contains local paths:$leaks; not packaged." >&2
        return 1
    fi
}
