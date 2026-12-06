# Signs the files of a GitHub release so the in-app updater accepts them.
# The private key stays on this computer (%USERPROFILE%\.owncut\owncut.key); the public
# half is compiled into the program (UPDATE_PUBLIC_KEY in crates/core/src/update.rs).
#
#   First time:   .\packaging\sign.ps1 -Keygen
#   Each release: push the tag, wait for the Release workflow, then
#                 .\packaging\sign.ps1 -Tag v0.1.4
#
# Until the .minisig files are uploaded, the updater offers nothing, so a release is
# never installed unsigned. Needs a logged-in gh and a built owncut.exe (cargo build --release).
param(
    [string]$Tag,
    [switch]$Keygen
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$repo = '7Jerrybf/owncut'
$keyFile = Join-Path $env:USERPROFILE '.owncut\owncut.key'
$exe = Join-Path $root 'target\release\owncut.exe'
if (-not (Test-Path $exe)) { throw "Build first: cargo build --release ($exe not found)" }

$secure = Read-Host 'Signing key password' -AsSecureString
$env:OWNCUT_SIGN_PASSWORD = [Runtime.InteropServices.Marshal]::PtrToStringAuto([Runtime.InteropServices.Marshal]::SecureStringToBSTR($secure))
try {
    if ($Keygen) {
        & $exe sign-keygen $keyFile
        if ($LASTEXITCODE -ne 0) { throw 'Key generation failed' }
        return
    }
    if (-not $Tag) { throw 'Pass -Tag vX.Y.Z (or -Keygen the first time)' }
    if (-not (Test-Path $keyFile)) { throw "Signing key not found: $keyFile (run with -Keygen first)" }

    $work = Join-Path ([IO.Path]::GetTempPath()) "owncut-sign-$PID"
    New-Item -ItemType Directory -Force $work | Out-Null
    try {
        gh release download $Tag --repo $repo --dir $work --pattern 'OwnCut-*'
        if ($LASTEXITCODE -ne 0) { throw 'Download failed' }
        $files = Get-ChildItem $work -File | Where-Object { $_.Extension -ne '.minisig' }
        if (-not $files) { throw "No release files found for $Tag" }
        foreach ($f in $files) {
            & $exe sign $keyFile $f.FullName
            if ($LASTEXITCODE -ne 0) { throw "Signing $($f.Name) failed" }
            gh release upload $Tag "$($f.FullName).minisig" --repo $repo --clobber
            if ($LASTEXITCODE -ne 0) { throw 'Upload failed' }
        }
        Write-Host "Signed and uploaded $($files.Count) file(s) for $Tag"
    } finally {
        Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
    }
} finally {
    Remove-Item Env:OWNCUT_SIGN_PASSWORD -ErrorAction SilentlyContinue
}
