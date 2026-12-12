# Routes a stand-in "Discord" through a local ssserver with the packaged engine and checks that
# only the stand-in's TCP and UDP reach ssserver. Needs administrator rights and Windows x64.
param(
    [Parameter(Mandatory)]
    [string]$Archive,
    [string]$WorkDirectory = (Join-Path ([IO.Path]::GetTempPath()) 'relay-desk-e2e')
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = Split-Path -Parent $PSScriptRoot
$releases = Get-Content -Raw -LiteralPath (Join-Path $root 'tools/phoenix-relay/releases.json') | ConvertFrom-Json
$tag = $releases.shadowsocks.tag
$asset, $assetSha256 = $releases.shadowsocks.assets.'win32-x64'

New-Item -ItemType Directory -Path $WorkDirectory -Force | Out-Null
$app = Join-Path $WorkDirectory 'app'
Expand-Archive -LiteralPath $Archive -DestinationPath $app -Force

$download = Join-Path $WorkDirectory $asset
Invoke-WebRequest -Uri "https://github.com/shadowsocks/shadowsocks-rust/releases/download/$tag/$asset" -OutFile $download
$actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $download).Hash
if ($actual -ne $assetSha256) {
    throw "$asset has SHA-256 $actual, expected $assetSha256."
}
$shadowsocks = Join-Path $WorkDirectory 'shadowsocks'
Expand-Archive -LiteralPath $download -DestinationPath $shadowsocks -Force

# Two Discord.exe copies in sibling app-* folders, like a Discord update, select one and match both.
$discordRoot = Join-Path $WorkDirectory 'Discord'
$tcpProbe = Join-Path $discordRoot 'app-1.0.1/Discord.exe'
$udpProbe = Join-Path $discordRoot 'app-1.0.2/Discord.exe'
New-Item -ItemType Directory -Path (Split-Path $tcpProbe), (Split-Path $udpProbe) -Force | Out-Null
Copy-Item -LiteralPath "$env:SystemRoot/System32/curl.exe" -Destination $tcpProbe
Copy-Item -LiteralPath "$env:SystemRoot/System32/WindowsPowerShell/v1.0/powershell.exe" -Destination $udpProbe
$dnsProbe = Join-Path $WorkDirectory 'dns-probe.ps1'
Set-Content -LiteralPath $dnsProbe -Value @'
param([string]$Server)
$ErrorActionPreference = 'Stop'
$query = [byte[]](0x52, 0x44, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7) + [Text.Encoding]::ASCII.GetBytes('example') +
    [byte[]](3) + [Text.Encoding]::ASCII.GetBytes('com') + [byte[]](0, 0, 1, 0, 1)
$udp = [Net.Sockets.UdpClient]::new()
$udp.Client.ReceiveTimeout = 5000
[void]$udp.Send($query, $query.Length, $Server, 53)
$sender = [Net.IPEndPoint]::new([Net.IPAddress]::Any, 0)
$reply = $udp.Receive([ref]$sender)
if ($reply[0] -ne 0x52 -or $reply[1] -ne 0x44) { throw 'Unexpected DNS answer.' }
"DNS answer of $($reply.Length) bytes from $sender"
'@

$key = [byte[]]::new(32)
[Security.Cryptography.RandomNumberGenerator]::Fill($key)
$password = [Convert]::ToBase64String($key)
$link = "ss://2022-blake3-aes-256-gcm:$([uri]::EscapeDataString($password))@127.0.0.1:8388"
$serverLog = Join-Path $WorkDirectory 'ssserver.log'
$engineLog = Join-Path $WorkDirectory 'engine.log'
$server = Start-Process -FilePath (Join-Path $shadowsocks 'ssserver.exe') -PassThru -NoNewWindow `
    -ArgumentList '-s', '127.0.0.1:8388', '-m', '2022-blake3-aes-256-gcm', '-k', $password, '-U', '-vvv' `
    -RedirectStandardOutput $serverLog -RedirectStandardError (Join-Path $WorkDirectory 'ssserver.err')
$engine = Start-Process -FilePath (Join-Path $app 'relay-desk.exe') -PassThru -NoNewWindow `
    -ArgumentList '--engine', $link, $tcpProbe `
    -RedirectStandardError $engineLog -RedirectStandardOutput (Join-Path $WorkDirectory 'engine.out')

try {
    $deadline = (Get-Date).AddSeconds(30)
    while (!(Select-String -LiteralPath $engineLog -Pattern 'Connected' -Quiet -ErrorAction SilentlyContinue)) {
        if ($engine.HasExited -or (Get-Date) -gt $deadline) {
            throw "The engine did not start: $(Get-Content -Raw -LiteralPath $engineLog)"
        }
        Start-Sleep -Milliseconds 500
    }

    # Run every probe even if one fails; the ssserver log decides the result.
    $PSNativeCommandUseErrorActionPreference = $false
    $routedTcp = & $tcpProbe -sS -m 20 -o NUL -w '%{http_code}' http://1.1.1.1/ 2>&1
    $directTcp = & "$env:SystemRoot/System32/curl.exe" -sS -m 20 -o NUL -w '%{http_code}' http://1.0.0.1/ 2>&1
    $routedUdp = & $udpProbe -NoProfile -ExecutionPolicy Bypass -File $dnsProbe -Server 8.8.8.8 2>&1
    $directUdp = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $dnsProbe -Server 9.9.9.9 2>&1
    Write-Output "Stand-in TCP: $routedTcp"
    Write-Output "Other process TCP: $directTcp"
    Write-Output "Stand-in UDP: $routedUdp"
    Write-Output "Other process UDP: $directUdp"
} finally {
    Stop-Process -InputObject $engine, $server -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
    Write-Output '--- engine log ---'
    Get-Content -LiteralPath $engineLog
    Write-Output '--- ssserver log ---'
    Get-Content -LiteralPath $serverLog
}

$log = Get-Content -Raw -LiteralPath $serverLog
$checks = [ordered]@{
    'stand-in TCP went through ssserver' = $log -match 'established tcp tunnel \S+ <-> 1\.1\.1\.1:80'
    'stand-in UDP went through ssserver' = $log -match 'udp relay \S+ -> 8\.8\.8\.8:53'
    'stand-in UDP answer came back through ssserver' = $log -match 'udp relay \S+ <- 8\.8\.8\.8:53'
    'stand-in got the DNS answer' = "$routedUdp" -match '^DNS answer'
    'stand-in TCP got an HTTP answer' = "$routedTcp" -match '^[1-5][0-9][0-9]$'
    'other process TCP stayed direct' = $log -notmatch '1\.0\.0\.1'
    'other process UDP stayed direct' = $log -notmatch '9\.9\.9\.9'
}
$failed = $false
foreach ($check in $checks.GetEnumerator()) {
    Write-Output "$(if ($check.Value) { 'PASS' } else { 'FAIL' }): $($check.Key)"
    $failed = $failed -or !$check.Value
}
if ($failed) {
    throw 'The routing check failed.'
}
