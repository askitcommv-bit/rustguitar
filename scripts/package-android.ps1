# Builds the RustGuitar Android APK with zero Gradle: cargo-ndk + javac + d8 + aapt2 + zipalign + apksigner.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\package-android.ps1                        # release universal (arm64-v8a + x86_64)
#   powershell -ExecutionPolicy Bypass -File scripts\package-android.ps1 -Abi arm64-v8a         # arm64-v8a only (physical phones/tablets)
#   powershell -ExecutionPolicy Bypass -File scripts\package-android.ps1 -Abi x86_64 -Debug     # fast debug build for x86_64 emulator
#   powershell -ExecutionPolicy Bypass -File scripts\package-android.ps1 -Install -Device <id>  # install and launch via adb
#
# Prerequisites:
#   - Android SDK (platform + build-tools) and NDK r26+
#   - JDK 17+ (javac, keytool)
#   - cargo-ndk (`cargo install cargo-ndk`)
#   - rustup targets: `rustup target add aarch64-linux-android x86_64-linux-android`

param(
    # Target ABI: "arm64-v8a", "x86_64", or "universal" (both arm64-v8a and x86_64).
    [ValidateSet("arm64-v8a", "x86_64", "universal")]
    [string]$Abi = "universal",
    # Build debug profile instead of release (much faster for testing).
    [switch]$Debug,
    # Install on the connected device (adb) after building and launch it.
    [switch]$Install,
    # adb serial to install to when multiple devices are connected.
    [string]$Device = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
. (Join-Path $PSScriptRoot "lib\LocalPaths.ps1")

$onWindows = ($PSVersionTable.PSVersion.Major -lt 6) -or $IsWindows
$exe = if ($onWindows) { ".exe" } else { "" }
$bat = if ($onWindows) { ".bat" } else { "" }

$package = "fun.askit.rustguitar"
$activity = "fun.askit.rustguitar.RustGuitarActivity"
$libName = "rustguitar"
$minSdk = 29
$targetSdk = 34
$androidDir = Join-Path $root "android"

# --- Locate Android SDK / NDK / Build Tools ----------------------------------------------------
function Find-Sdk {
    foreach ($c in @(
        $env:ANDROID_HOME,
        $env:ANDROID_SDK_ROOT,
        (Join-Path ([Environment]::GetFolderPath("LocalApplicationData")) "Android\Sdk"),
        (Join-Path $HOME "Android/Sdk"),
        (Join-Path $HOME "Library/Android/sdk")
    )) {
        if ($c -and (Test-Path (Join-Path $c "platforms"))) { return (Resolve-Path $c).Path }
    }
    throw "Android SDK not found: set ANDROID_HOME"
}

function Newest([string]$dir, [string]$filter = "*") {
    Get-ChildItem $dir -Directory -Filter $filter |
        Where-Object { $_.Name -match '^\d+(\.\d+)*$' -or $_.Name -match '^android-\d+$' } |
        Sort-Object { [version](($_.Name -replace '^android-', '') + $(if ($_.Name -match '^android-') { '.0' } else { '' })) } |
        Select-Object -Last 1
}

$sdk = Find-Sdk
$env:ANDROID_HOME = $sdk
$buildTools = (Newest (Join-Path $sdk "build-tools")).FullName
$platform = (Newest (Join-Path $sdk "platforms") "android-*").FullName
$androidJar = Join-Path $platform "android.jar"

if (-not $env:ANDROID_NDK_HOME) {
    $ndk = Get-ChildItem (Join-Path $sdk "ndk") -Directory |
        Where-Object { $_.Name -match '^(\d+)\.\d+\.\d+$' -and [int]$Matches[1] -ge 26 } |
        Sort-Object { [version]$_.Name } | Select-Object -Last 1
    if (-not $ndk) { throw "No NDK r26+ under $sdk\ndk: install one or set ANDROID_NDK_HOME" }
    $env:ANDROID_NDK_HOME = $ndk.FullName
}

$aapt2 = Join-Path $buildTools "aapt2$exe"
$d8 = Join-Path $buildTools "d8$bat"
$zipalign = Join-Path $buildTools "zipalign$exe"
$apksigner = Join-Path $buildTools "apksigner$bat"
$adb = Join-Path $sdk "platform-tools\adb$exe"
foreach ($t in @($aapt2, $d8, $zipalign, $apksigner, $androidJar)) {
    if (-not (Test-Path $t)) { throw "Missing SDK tool: $t" }
}
Write-Host "SDK $sdk | build-tools $(Split-Path -Leaf $buildTools) | $(Split-Path -Leaf $platform) | NDK $(Split-Path -Leaf $env:ANDROID_NDK_HOME)"

# --- Version -----------------------------------------------------------------------------------
$version = (Select-String -Path "Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value
if ($version -notmatch '^(\d+)\.(\d+)\.(\d+)$') { throw "Workspace version '$version' isn't MAJOR.MINOR.PATCH" }
$major = [int]$Matches[1]; $minor = [int]$Matches[2]; $patch = [int]$Matches[3]
$versionCode = $major * 1000000 + $minor * 1000 + $patch
$versionName = $version

$profile = if ($Debug) { "debug" } else { "release" }
$suffix = if ($Abi -eq "universal") { "" } else { "-$Abi" }
$debugTag = if ($Debug) { "-debug" } else { "" }
$distDir = Join-Path $root "dist\android"
New-Item -ItemType Directory -Force $distDir | Out-Null
$out = Join-Path $distDir "RustGuitar-v$version$suffix$debugTag.apk"

$stage = Join-Path $root "target\android-stage"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null

# --- Compile Java helpers first (fast fail on syntax errors) -----------------------------------
$javaSrc = @(Get-ChildItem (Join-Path $androidDir "java") -Recurse -Filter *.java | ForEach-Object { $_.FullName })
if ($javaSrc.Count -eq 0) { throw "No Java sources found under $androidDir\java" }
$classes = Join-Path $stage "classes"
New-Item -ItemType Directory -Force $classes | Out-Null
& javac --release 11 -encoding UTF-8 '-implicit:none' -nowarn -classpath $androidJar -d $classes @javaSrc
if ($LASTEXITCODE -ne 0) { throw "javac failed" }
$classFiles = @(Get-ChildItem $classes -Recurse -Filter *.class | ForEach-Object { $_.FullName })
& $d8 --release --min-api $minSdk --lib $androidJar --output $stage @classFiles
if ($LASTEXITCODE -ne 0) { throw "d8 failed" }
$dex = Join-Path $stage "classes.dex"

# --- Compile Rust native libraries -------------------------------------------------------------
$abiMap = @{
    "arm64-v8a" = "aarch64-linux-android"
    "x86_64"    = "x86_64-linux-android"
}
$targetAbis = if ($Abi -eq "universal") { @("arm64-v8a", "x86_64") } else { @($Abi) }
$builtLibs = @()

foreach ($a in $targetAbis) {
    $triple = $abiMap[$a]
    Write-Host "Building librustguitar.so for $a ($triple, $profile)..."
    # 16 KB page alignment required for Android 15+ devices (backwards compatible with 4 KB devices),
    # and no local paths in the library (lib\LocalPaths.ps1).
    $env:CARGO_ENCODED_RUSTFLAGS = (@("-Clink-arg=-Wl,-z,max-page-size=16384") + (Get-RemapRustFlags $root)) -join [char]0x1f
    if (-not $Debug) {
        $env:CARGO_PROFILE_RELEASE_STRIP = "symbols"
    }
    try {
        $cargoArgs = @("ndk", "-t", $a, "--platform", "$minSdk", "rustc", "-p", "rustguitar", "--lib", "--crate-type", "cdylib")
        if (-not $Debug) { $cargoArgs += "--release" }
        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo ndk rustc failed for $a" }
    } finally {
        Remove-Item Env:CARGO_PROFILE_RELEASE_STRIP, Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
    }
    $so = Join-Path $root "target\$triple\$profile\lib$libName.so"
    if (-not (Test-Path $so)) { throw "Expected native library not found: $so" }
    if (-not $Debug) { Assert-NoLocalPaths $so $root }
    $builtLibs += ,@($a, $so)
}

# --- Package APK -------------------------------------------------------------------------------
$resZip = Join-Path $stage "res.zip"
& $aapt2 compile --dir (Join-Path $androidDir "res") -o $resZip
if ($LASTEXITCODE -ne 0) { throw "aapt2 compile failed" }
$unsigned = Join-Path $stage "unsigned.apk"
& $aapt2 link -o $unsigned -I $androidJar --manifest (Join-Path $androidDir "AndroidManifest.xml") `
    --min-sdk-version $minSdk --target-sdk-version $targetSdk --version-code $versionCode --version-name $versionName `
    --auto-add-overlay $resZip
if ($LASTEXITCODE -ne 0) { throw "aapt2 link failed" }

Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::Open($unsigned, [System.IO.Compression.ZipArchiveMode]::Update)
try {
    $dexEntry = [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $dex, "classes.dex", [System.IO.Compression.CompressionLevel]::Optimal)
    $dexEntry.LastWriteTime = [DateTimeOffset]::new(2000, 1, 1, 0, 0, 0, [TimeSpan]::Zero)
    foreach ($pair in $builtLibs) {
        $a = $pair[0]; $so = $pair[1]
        $entry = [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $so, "lib/$a/lib$libName.so", [System.IO.Compression.CompressionLevel]::Optimal)
        $entry.LastWriteTime = [DateTimeOffset]::new(2000, 1, 1, 0, 0, 0, [TimeSpan]::Zero)
    }
} finally {
    $zip.Dispose()
}

$aligned = Join-Path $stage "aligned.apk"
& $zipalign -f -p 4 $unsigned $aligned
if ($LASTEXITCODE -ne 0) { throw "zipalign failed" }

# Signing: use RUSTGUITAR_ANDROID_KEYSTORE if provided, else standard Android debug keystore.
$ks = $env:RUSTGUITAR_ANDROID_KEYSTORE
$ksPass = $env:RUSTGUITAR_ANDROID_KEYSTORE_PASS
$alias = $env:RUSTGUITAR_ANDROID_KEY_ALIAS
if (-not $ks) {
    $ks = Join-Path $HOME ".android\debug.keystore"
    $ksPass = "android"
    $alias = "androiddebugkey"
    if (-not (Test-Path $ks)) {
        New-Item -ItemType Directory -Force (Split-Path $ks) | Out-Null
        & keytool -genkeypair -keystore $ks -storepass android -keypass android -alias androiddebugkey `
            -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
        if ($LASTEXITCODE -ne 0) { throw "keytool failed" }
    }
}

$signed = Join-Path $stage "signed.apk"
& $apksigner sign --ks $ks --ks-pass "pass:$ksPass" --key-pass "pass:$ksPass" --ks-key-alias $alias --out $signed $aligned
if ($LASTEXITCODE -ne 0) { throw "apksigner sign failed" }
& $apksigner verify $signed
if ($LASTEXITCODE -ne 0) { throw "apksigner verify failed" }

Copy-Item -Force $signed $out
$hash = (Get-FileHash -Path $out -Algorithm SHA256).Hash.ToLower()
Set-Content -Path "$out.sha256" -Value "$hash  $(Split-Path -Leaf $out)" -Encoding Ascii
$mb = [Math]::Round((Get-Item $out).Length / 1MB, 1)
Write-Host "Built $out ($mb MB)"
Write-Host "SHA256 $hash"

if ($Install) {
    $adbArgs = @()
    if ($Device) { $adbArgs += @("-s", $Device) }
    & $adb @adbArgs install -r $out
    if ($LASTEXITCODE -ne 0) { throw "adb install failed" }
    & $adb @adbArgs shell am start -n "$package/$activity" | Out-Null
    Write-Host "Installed and launched on device"
}
