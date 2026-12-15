# Keeps the builder's own folders out of shipped binaries: scanners pull paths like
# C:\AIdev\... out of published files and request them from our servers.
# Dot-source it from a package script:  . (Join-Path $PSScriptRoot "lib\LocalPaths.ps1")
# Bash twin for the Linux and macOS scripts: local-paths.sh.

# The folders whose names must not ship: the workspace, the cargo home (downloaded crates)
# and the user's home.
function Get-LocalFolders([string]$Root) {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
    @($Root, $cargoHome, $HOME) | Where-Object { $_ } | Select-Object -Unique
}

# rustc flags that rewrite source paths (panic locations, build-script OUT_DIR includes) of the
# workspace and of downloaded crates to neutral prefixes; the standard library is already
# /rustc/<hash>. Join with [char]0x1f into CARGO_ENCODED_RUSTFLAGS, so paths with spaces stay whole.
function Get-RemapRustFlags([string]$Root) {
    $cargoHome = (Get-LocalFolders $Root)[1]
    @("--remap-path-prefix=$Root=rustguitar", "--remap-path-prefix=$cargoHome=cargo")
}

# Throws when $File holds any local folder, with \ or /, as bytes or as UTF-16.
function Assert-NoLocalPaths([string]$File, [string]$Root) {
    $latin1 = [System.Text.Encoding]::GetEncoding(28591)
    $bytes = $latin1.GetString([System.IO.File]::ReadAllBytes($File))
    $leaks = foreach ($dir in Get-LocalFolders $Root) {
        foreach ($form in @($dir.Replace('/', '\'), $dir.Replace('\', '/'))) {
            foreach ($needle in @($form, $latin1.GetString([System.Text.Encoding]::Unicode.GetBytes($form)))) {
                if ($bytes.IndexOf($needle, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) { $form; break }
            }
        }
    }
    if ($leaks) { throw "$File contains local paths ($(($leaks | Select-Object -Unique) -join ', ')): not packaged." }
}
