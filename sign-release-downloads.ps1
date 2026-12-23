# Signs a draft release's Windows ARM64, Linux and macOS downloads for the auto-updater.
#
#   powershell -ExecutionPolicy Bypass -File sign-release-downloads.ps1 <version>
#
# An installed Qucord only installs a download that carries a signature made
# with Qucord's update key (apps/qucord/src/updater.rs). build-installer.cmd
# signs the Windows x64 installer where it's built. The other downloads
# are built by GitHub Actions when the version's tag is pushed and attached
# to the draft release, so they're signed afterwards, here, where the key is:
# this downloads them from the draft, checks them against the checksums the
# build published, signs them with qucord-sign and attaches the .sig files.
# Run it before publishing the release: a published release can't take files.

param([Parameter(Mandatory = $true)][string]$Version)
$ErrorActionPreference = 'Stop'
$repo = 'remshinigami/Qucord'
$tag = "v$Version"
$sign = Join-Path $PSScriptRoot 'target\release\qucord-sign.exe'
if (-not (Test-Path $sign)) { throw "qucord-sign isn't built: run build-installer.cmd first." }

$isDraft = gh release view $tag -R $repo --json isDraft --jq .isDraft
if ($LASTEXITCODE -ne 0) { throw "There's no release $tag." }
if ($isDraft -ne 'true') { throw "$tag is already published, so it can't take files any more." }

$out = Join-Path $PSScriptRoot "dist\$tag-downloads"
New-Item -ItemType Directory -Force $out | Out-Null
$files = @(
    "QucordSetup-$Version-arm64.exe"
    "Qucord-$Version-linux-x86_64.tar.gz"
    "Qucord-$Version-linux-aarch64.tar.gz"
    "Qucord-$Version-macos-universal.dmg"
)
foreach ($file in $files) {
    Write-Host "Checking the draft for $file and $file.sha256"
    gh release download $tag -R $repo -D $out --clobber -p $file -p "$file.sha256"
    if ($LASTEXITCODE -ne 0) { throw "Wait for the Windows ARM64, Linux x86_64 and aarch64, and macOS builds. Couldn't download $file and $file.sha256." }
    $path = Join-Path $out $file
    $expected = ((Get-Content (Join-Path $out "$file.sha256") -Raw) -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash $path -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expected -ne $actual) { throw "$file doesn't match its published checksum." }
    & $sign sign $path $Version
    if ($LASTEXITCODE -ne 0) { throw "qucord-sign couldn't sign $file." }
    gh release upload $tag -R $repo "$path.sig" --clobber
    if ($LASTEXITCODE -ne 0) { throw "Couldn't attach $file.sig." }
    Write-Host "Signed and attached $file.sig"
}
