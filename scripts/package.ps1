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
$executable = if ($isWindowsTarget) { 'relay-desk.exe' } else { 'relay-desk' }
$extension = if ($isWindowsTarget) { 'zip' } else { 'tar.gz' }
$binary = Join-Path $TargetDirectory $Target 'release' $executable
$destination = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
$archive = Join-Path $destination "relay-desk-$version-$Target.$extension"
$staging = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))

try {
    Copy-Item -LiteralPath $binary -Destination $staging.FullName
    foreach ($file in @('README.md', 'CHANGELOG.md', 'RUNE-LICENSE.txt', 'RUNE-THIRD-PARTY-NOTICES.md', 'SHADOWSOCKS-LICENSE.txt')) {
        Copy-Item -LiteralPath (Join-Path $root $file) -Destination $staging.FullName
    }
    if ($isWindowsTarget) {
        Compress-Archive -Path (Join-Path $staging.FullName '*') -DestinationPath $archive -Force
    } else {
        chmod 0755 (Join-Path $staging.FullName $executable)
        tar -czf $archive -C $staging.FullName .
    }
    Write-Output $archive
} finally {
    foreach ($file in Get-ChildItem -LiteralPath $staging.FullName -File) {
        Remove-Item -LiteralPath $file.FullName
    }
    Remove-Item -LiteralPath $staging.FullName
}
