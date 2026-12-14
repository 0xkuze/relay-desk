param(
    [Parameter(Mandatory)]
    [ValidateSet(
        'x86_64-pc-windows-msvc', 'aarch64-pc-windows-msvc',
        'x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu',
        'x86_64-apple-darwin', 'aarch64-apple-darwin'
    )]
    [string]$Target,
    [string]$TargetDirectory = 'target',
    [string]$OutputDirectory = 'dist'
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content -Raw -LiteralPath (Join-Path $root 'Cargo.toml')
$version = [regex]::Match($manifest, '(?m)^version = "([0-9]+\.[0-9]+\.[0-9]+)"\r?$').Groups[1].Value
if (!$version) {
    throw 'Cargo.toml must specify a stable release version.'
}
if ($env:GITHUB_REF_TYPE -eq 'tag' -and $env:GITHUB_REF_NAME -cne "v$version") {
    throw "Release tag $env:GITHUB_REF_NAME must match Cargo.toml (v$version)."
}

$isWindowsTarget = $Target.EndsWith('-windows-msvc')
$isMacTarget = $Target.EndsWith('-apple-darwin')
$executable = if ($isWindowsTarget) { 'relay-desk.exe' } else { 'relay-desk' }
$extension = if ($isWindowsTarget) { 'zip' } else { 'tar.gz' }
$binary = Join-Path $TargetDirectory $Target 'release' $executable
$destination = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
$archive = Join-Path $destination "relay-desk-$version-$Target.$extension"
# WinDivert 2.2.2 ships no ARM64 driver, so only the x64 package can route traffic.
$windivertUrl = 'https://github.com/basil00/WinDivert/releases/download/v2.2.2/WinDivert-2.2.2-A.zip'
$windivertSha256 = '63cb41763bb4b20f600b6de04e991a9c2be73279e317d4d82f237b150c5f3f15'
$staging = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))

try {
    if ($isMacTarget) {
        # On macOS only the menu bar app can route, so the download is the app with the binary inside.
        bash (Join-Path $root 'macos/build-app.sh') (Resolve-Path -LiteralPath $binary).Path | Out-Host
        cp -R (Join-Path $root 'macos/build/RelayDesk.app') $staging.FullName
    } else {
        Copy-Item -LiteralPath $binary -Destination $staging.FullName
    }
    foreach ($file in @('README.md', 'CHANGELOG.md', 'RUNE-LICENSE.txt', 'RUNE-THIRD-PARTY-NOTICES.md', 'SHADOWSOCKS-LICENSE.txt')) {
        Copy-Item -LiteralPath (Join-Path $root $file) -Destination $staging.FullName
    }
    if ($Target -eq 'x86_64-pc-windows-msvc') {
        $download = Join-Path $staging.FullName 'windivert.zip'
        Invoke-WebRequest -Uri $windivertUrl -OutFile $download
        $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $download).Hash
        if ($actual -ne $windivertSha256) {
            throw "WinDivert download has SHA-256 $actual, expected $windivertSha256."
        }
        $extracted = Join-Path $staging.FullName 'windivert'
        Expand-Archive -LiteralPath $download -DestinationPath $extracted
        $release = Join-Path $extracted 'WinDivert-2.2.2-A'
        foreach ($file in @('WinDivert.dll', 'WinDivert64.sys')) {
            Copy-Item -LiteralPath (Join-Path $release 'x64' $file) -Destination $staging.FullName
        }
        Copy-Item -LiteralPath (Join-Path $release 'LICENSE') -Destination (Join-Path $staging.FullName 'WINDIVERT-LICENSE.txt')
        Remove-Item -LiteralPath $download, $extracted -Recurse
    }
    if ($isWindowsTarget) {
        Compress-Archive -Path (Join-Path $staging.FullName '*') -DestinationPath $archive -Force
    } else {
        if (!$isMacTarget) {
            chmod 0755 (Join-Path $staging.FullName $executable)
        }
        tar -czf $archive -C $staging.FullName .
    }
    Write-Output $archive
} finally {
    Remove-Item -LiteralPath $staging.FullName -Recurse -Force
}
