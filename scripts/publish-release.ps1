# Publishes a build made by scripts\package.ps1 as a GitHub release, the way the in-app updater
# expects it (src/product.rs, crates/rg-services/src/updater.rs):
#   tag v<version>, assets RustGuitar-v<version>.exe and RustGuitar-v<version>.exe.sha256,
#   release notes from release-notes\v<version>.md (the updater shows them as plain text).
#
# By default the release is a DRAFT: the updater only sees published releases (releases/latest),
# so nobody gets it until you press "Publish release" on GitHub. -Publish publishes it at once.
#
# Before the first release, once: create the repository and push main (GITHUB_REPO in src/product.rs):
#   gh repo create askitcommv-bit/rustguitar --public --source . --push --description "..."
# Then, after Settings → General → Features → Sponsorships is ticked, .github/FUNDING.yml shows the
# Sponsor button (askit.fun/rustguitar/support).
#
# Usage:  powershell -ExecutionPolicy Bypass -File scripts\publish-release.ps1 [-Publish]

param([switch]$Publish)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# The same repository the app checks for updates
$repo = (Select-String -Path "crates\rustguitar-app\src\product.rs" -Pattern 'GITHUB_REPO: &str = "(.+)"').Matches.Groups[1].Value
$version = (Select-String -Path "Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value
if (-not $repo -or -not $version) { throw "Couldn't read GITHUB_REPO from product.rs or the version from Cargo.toml" }
$tag = "v$version"
$exe = "dist\RustGuitar-$tag.exe"
$sha = "$exe.sha256"
$manifest = "dist\build-manifest-$tag.json"
$notes = "release-notes\$tag.md"

# Everything must be there, and must be the build this commit makes
foreach ($f in @($exe, $sha, $manifest, $notes)) {
    if (-not (Test-Path $f)) { throw "Missing $f. Build with scripts\package.ps1, and write the release notes in $notes." }
}
$expected = ((Get-Content $sha -Raw) -split '\s+')[0].ToLower()
$actual = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
if ($expected -ne $actual) { throw "$exe doesn't match ${sha}: rebuild with scripts\package.ps1." }
$built = Get-Content $manifest -Raw | ConvertFrom-Json
if ($built.gitDirty) { throw "$exe was built with uncommitted changes (its title shows '+'): commit, bump the version and rebuild." }
$head = (git rev-parse --short HEAD)
if ($built.gitCommit -ne $head) { throw "$exe was built from $($built.gitCommit), but HEAD is $head. Rebuild, or check out $($built.gitCommit)." }

# The repository and the tag
# Probes whose failure is an answer, not an error: under Windows PowerShell 5.1 a native command
# writing to stderr while $ErrorActionPreference is Stop aborts the script, so run them leniently.
function Test-Native([scriptblock]$cmd) {
    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try { & $cmd 2>&1 | Out-Null; return ($LASTEXITCODE -eq 0) } finally { $ErrorActionPreference = $prev }
}

if (-not (Test-Native { gh repo view $repo --json name })) { throw "github.com/$repo doesn't exist yet (or gh isn't signed in): see the top of this script." }
if (Test-Native { gh release view $tag --repo $repo }) { throw "Release $tag already exists on ${repo}: bump the version for a new one." }
$null = Test-Native { git fetch --quiet origin }
$prev = $ErrorActionPreference; $ErrorActionPreference = "Continue"
$pushed = git branch -r --contains $head 2>$null
$ErrorActionPreference = $prev
if (-not $pushed) { throw "Commit $head isn't on GitHub yet: push it first, so the tag points at the code it was built from." }

$ghArgs = @($tag, $exe, $sha, "--repo", $repo, "--target", (git rev-parse HEAD), "--title", "RustGuitar $version", "--notes-file", $notes)
if (-not $Publish) { $ghArgs += "--draft" }
gh release create @ghArgs
if ($LASTEXITCODE -ne 0) { throw "gh release create failed" }

if ($Publish) {
    Write-Host "Published $tag on github.com/$repo. Running copies will offer it within 12 hours, or at once with Help → Check for updates."
} else {
    Write-Host "Draft $tag created on github.com/$repo/releases. Check it, then press Publish release; until then the updater doesn't see it."
}
