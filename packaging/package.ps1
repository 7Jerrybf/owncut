# Builds the release binaries and produces the files attached to a GitHub release:
#   dist\OwnCut-<version>-win64.zip   portable build
#   dist\OwnCut-Setup-<version>.exe   installer (needs Inno Setup 6)
# The names must match `Install::asset_name` in crates/core/src/update.rs.
param(
    # Fail instead of skipping when Inno Setup is missing.
    [switch]$RequireInstaller,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'

$manifest = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') { throw 'Cannot read the version from Cargo.toml' }
$version = $Matches[1]

if (-not $SkipBuild) {
    Push-Location $root
    try {
        cargo build --release --locked
        if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    } finally { Pop-Location }
}

$release = Join-Path $root 'target\release'
$stage = Join-Path $dist 'stage'
if (Test-Path -LiteralPath $dist) { Remove-Item -LiteralPath $dist -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null

foreach ($file in 'owncut.exe', 'DirectML.dll') {
    Copy-Item -LiteralPath (Join-Path $release $file) -Destination $stage
}
foreach ($file in 'LICENSE', 'README.md', 'THIRD-PARTY.md') {
    Copy-Item -LiteralPath (Join-Path $root $file) -Destination $stage
}

# Bundle the latest yt-dlp, checked against the checksums published with the same release.
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$ProgressPreference = 'SilentlyContinue'
$headers = @{ 'User-Agent' = 'OwnCut-packaging' }
if ($env:GH_TOKEN) { $headers.Authorization = "Bearer $env:GH_TOKEN" }
$latest = Invoke-RestMethod -Headers $headers -Uri 'https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest'
$base = "https://github.com/yt-dlp/yt-dlp/releases/download/$($latest.tag_name)"
$ytdlp = Join-Path $stage 'yt-dlp.exe'
$sums = Join-Path $dist 'SHA2-256SUMS'
Invoke-WebRequest -UseBasicParsing -Uri "$base/yt-dlp.exe" -OutFile $ytdlp
Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA2-256SUMS" -OutFile $sums
$line = Get-Content -LiteralPath $sums | Where-Object { $_ -match '^[0-9a-fA-F]{64}\s+yt-dlp\.exe$' }
if (-not $line) { throw 'No checksum for yt-dlp.exe' }
$expected = ($line -split '\s+')[0]
if ((Get-FileHash -LiteralPath $ytdlp -Algorithm SHA256).Hash -ne $expected) { throw 'yt-dlp.exe checksum mismatch' }
Remove-Item -LiteralPath $sums
Write-Host "Bundled yt-dlp $($latest.tag_name)"

# Ship the Visual C++ runtime next to the program so a fresh Windows can start it.
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $vswhere -latest -products '*' -property installationPath
$crt = Get-ChildItem -Path (Join-Path $vs 'VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT') -Directory |
    Sort-Object FullName | Select-Object -Last 1
if (-not $crt) { throw 'Visual C++ redistributable files not found' }
foreach ($file in 'msvcp140.dll', 'msvcp140_1.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') {
    Copy-Item -LiteralPath (Join-Path $crt.FullName $file) -Destination $stage
}

$iscc = @(
    (Get-Command iscc -ErrorAction SilentlyContinue).Source
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1

if ($iscc) {
    & $iscc "/DVersion=$version" "/DStage=$stage" "/O$dist" (Join-Path $PSScriptRoot 'owncut.iss')
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
} elseif ($RequireInstaller) {
    throw 'Inno Setup 6 is not installed'
} else {
    Write-Warning 'Inno Setup 6 is not installed; skipping the installer.'
}

# The marker tells the program it is a portable copy, so it updates by replacing files.
Set-Content -LiteralPath (Join-Path $stage 'owncut-portable.txt') -Encoding ascii -Value 'Portable build. Keep this file so automatic updates work.'
$zip = Join-Path $dist "OwnCut-$version-win64.zip"
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip

Get-ChildItem -LiteralPath $dist -File | ForEach-Object { '{0}  {1:N1} MB' -f $_.Name, ($_.Length / 1MB) }
