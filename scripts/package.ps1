# Builds an optimized RustGuitar and copies it to dist\ with the version in its name,
# e.g. dist\RustGuitar-v0.1.1.exe, plus dist\build-manifest-v0.1.1.json (commit, size, SHA-256).
# Publishing: attach RustGuitar-v<ver>.exe and RustGuitar-v<ver>.exe.sha256 to a GitHub release
# tagged v<ver>. The in-app updater looks for exactly that exe name and checks the download
# against the .sha256 file when it is there.
# The debug symbols go to dist\symbols\RustGuitar-v0.1.1.pdb: they are not needed to run the app,
# but they turn a crash report or profile of that exact build into readable function names.
# The window title shows the version, build number (commit count) and commit ("+" = uncommitted).
#
# Every build handed out gets its own version: bump `version` under [workspace.package] in
# Cargo.toml first; this script refuses to replace an existing build.
#
# Usage (from anywhere):  powershell -ExecutionPolicy Bypass -File scripts\package.ps1

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path "Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value
if (-not $version) { throw "No workspace version in Cargo.toml" }

$name = "RustGuitar-v$version"
$out = "dist\$name.exe"
$pdbOut = "dist\symbols\$name.pdb"
$manifest = "dist\build-manifest-v$version.json"
if (Test-Path $out) {
    throw "$out already exists: bump the version in Cargo.toml for a new build."
}

# Built in its own target directory, so a copy running from target\release (or another cargo
# build in progress there) never blocks packaging. A running copy of a packaged build would.
$target = "target\package"
$built = Join-Path $root "$target\release\rustguitar.exe"
$running = Get-Process rustguitar -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $built }
if ($running) { throw "RustGuitar is running from $target\release: close it, then run this again." }

# No local paths in a published exe: scanners pull them out of binaries and request them from
# our servers. Source paths (panic locations, build-script OUT_DIR includes) of this workspace and
# of downloaded crates are rewritten to neutral prefixes; the standard library is already
# /rustc/<hash>. The separator of CARGO_ENCODED_RUSTFLAGS (0x1f) keeps paths with spaces whole.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$root=rustguitar", "--remap-path-prefix=$cargoHome=cargo") -join [char]0x1f
try {
    cargo build --release -p rustguitar --target-dir $target
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally {
    Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
}

# Check before anything reaches dist\: any spelling of a local folder, as bytes or UTF-16.
$bytes = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($built))
$leaks = foreach ($dir in @($root, $cargoHome, $env:USERPROFILE)) {
    foreach ($form in @($dir, $dir.Replace('\', '/'))) {
        foreach ($needle in @($form, [System.Text.Encoding]::GetEncoding(28591).GetString([System.Text.Encoding]::Unicode.GetBytes($form)))) {
            if ($bytes.IndexOf($needle, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) { $form; break }
        }
    }
}
if ($leaks) { throw "$built contains local paths ($(($leaks | Select-Object -Unique) -join ', ')): not packaged." }

New-Item -ItemType Directory -Force "dist\symbols" | Out-Null
Copy-Item $built $out
Copy-Item "$target\release\rustguitar.pdb" $pdbOut -Force

$commit = (git rev-parse --short HEAD 2>$null)
$dirty = [bool](git status --porcelain --untracked-files=no 2>$null)
$file = Get-Item $out
$sha256 = (Get-FileHash $out -Algorithm SHA256).Hash.ToLower()
# sha256sum format, for the GitHub release next to the exe (read by the in-app updater)
[System.IO.File]::WriteAllText((Join-Path $root "$out.sha256"), "$sha256  $($file.Name)`n")
[ordered]@{
    appName      = "RustGuitar"
    version      = $version
    build        = [int](git rev-list --count HEAD 2>$null)
    gitCommit    = $commit
    gitDirty     = $dirty
    buildDate    = (Get-Date).ToUniversalTime().ToString("o")
    platform     = "windows-x64"
    artifacts    = @(
        [ordered]@{
            file      = $file.Name
            type      = "Desktop application"
            sizeBytes = $file.Length
            sizeMb    = "{0:N2} MB" -f ($file.Length / 1MB)
            sha256    = $sha256
        }
    )
    symbols      = "symbols\$name.pdb"
} | ConvertTo-Json -Depth 4 | ForEach-Object { [System.IO.File]::WriteAllText((Join-Path $root $manifest), $_) } # UTF-8 without BOM

Write-Host "Built $out ($('{0:N1}' -f ($file.Length / 1MB)) MB) and $out.sha256, symbols in $pdbOut, manifest $manifest"
if ($dirty) { Write-Host "Note: built with uncommitted changes, so the title shows '$commit+'." }
