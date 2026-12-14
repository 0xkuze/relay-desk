# Routes a stand-in "Discord" through a local ssserver with the packaged engine and checks that
# only the stand-in's TCP and UDP reach ssserver, and that only the stand-in's IPv6 is blocked.
# Needs administrator rights and Windows x64.
param(
    [Parameter(Mandatory)]
    [string]$Archive,
    [string]$WorkDirectory = (Join-Path ([IO.Path]::GetTempPath()) 'relay-desk-e2e')
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
# The same shadowsocks-rust release that server/install.sh pins.
$tag = 'v1.25.0'
$asset = 'shadowsocks-v1.25.0.x86_64-pc-windows-msvc.zip'
$assetSha256 = '882151ea5c52941d4a3360ebd12c74c6d6bd1b599596089ef1811b379c705666'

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

# The runner has no IPv6, so give it a documentation address and a route to a documentation
# network through a permanent neighbour: IPv6 sent there leaves on the wire and is lost.
$interface = (Get-NetRoute -DestinationPrefix 0.0.0.0/0 | Sort-Object RouteMetric | Select-Object -First 1).InterfaceIndex
New-NetIPAddress -InterfaceIndex $interface -IPAddress 2001:db8::2 -PrefixLength 64 | Out-Null
New-NetNeighbor -InterfaceIndex $interface -IPAddress 2001:db8::1 -LinkLayerAddress 02-00-00-00-00-01 -State Permanent | Out-Null
New-NetRoute -InterfaceIndex $interface -DestinationPrefix 2001:db8:1::/64 -NextHop 2001:db8::1 | Out-Null
$deadline = (Get-Date).AddSeconds(15)
while ((Get-NetIPAddress -IPAddress 2001:db8::2).AddressState -ne 'Preferred') {
    if ((Get-Date) -gt $deadline) { throw 'The test IPv6 address did not become usable.' }
    Start-Sleep -Milliseconds 500
}
$trace = Join-Path $WorkDirectory 'ipv6.etl'
$traceText = Join-Path $WorkDirectory 'ipv6.txt'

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

    # Both IPv6 attempts time out; the network trace shows which ones left the machine.
    pktmon filter remove | Out-Null
    pktmon filter add relay-desk-ipv6 -i 2001:db8:1::1 | Out-Null
    pktmon start --capture --comp nics --file-name $trace | Out-Null
    & $tcpProbe -sS -g -m 5 --local-port 40081 -o NUL 'http://[2001:db8:1::1]:81/' 2>&1 | Out-Null
    & "$env:SystemRoot/System32/curl.exe" -sS -g -m 5 --local-port 40082 -o NUL 'http://[2001:db8:1::1]:82/' 2>&1 | Out-Null
    pktmon stop | Out-Null
    pktmon format $trace -o $traceText | Out-Null
    Write-Output '--- IPv6 trace ---'
    Get-Content -LiteralPath $traceText | Select-String '2001:db8:1::1' | Select-Object -First 20
} finally {
    Stop-Process -InputObject $engine, $server -Force -ErrorAction SilentlyContinue
    Remove-NetRoute -DestinationPrefix 2001:db8:1::/64 -Confirm:$false -ErrorAction SilentlyContinue
    Remove-NetNeighbor -IPAddress 2001:db8::1 -Confirm:$false -ErrorAction SilentlyContinue
    Remove-NetIPAddress -IPAddress 2001:db8::2 -Confirm:$false -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
    Write-Output '--- engine log ---'
    Get-Content -LiteralPath $engineLog
    Write-Output '--- ssserver log ---'
    Get-Content -LiteralPath $serverLog
}

$log = Get-Content -Raw -LiteralPath $serverLog
$engineText = Get-Content -Raw -LiteralPath $engineLog
$ipv6Trace = Get-Content -Raw -LiteralPath $traceText
$checks = [ordered]@{
    'stand-in TCP went through ssserver' = $log -match 'established tcp tunnel \S+ <-> 1\.1\.1\.1:80'
    'stand-in UDP went through ssserver' = $log -match 'udp relay \S+ -> 8\.8\.8\.8:53'
    'stand-in UDP answer came back through ssserver' = $log -match 'udp relay \S+ <- 8\.8\.8\.8:53'
    'stand-in got the DNS answer' = "$routedUdp" -match '^DNS answer'
    'stand-in TCP got an HTTP answer' = "$routedTcp" -match '^[1-5][0-9][0-9]$'
    'other process TCP stayed direct' = $log -notmatch '1\.0\.0\.1'
    'other process UDP stayed direct' = $log -notmatch '9\.9\.9\.9'
    'engine dropped the stand-in IPv6 as Discord' = $engineText -match 'Dropped IPv6 TCP from local port 40081: it belongs to Discord'
    'stand-in IPv6 never left the machine' = $ipv6Trace -notmatch '40081'
    'engine left the other process IPv6 alone' = $engineText -notmatch 'local port 40082'
    'other process IPv6 left the machine' = $ipv6Trace -match '40082'
}
$failed = $false
foreach ($check in $checks.GetEnumerator()) {
    Write-Output "$(if ($check.Value) { 'PASS' } else { 'FAIL' }): $($check.Key)"
    $failed = $failed -or !$check.Value
}
if ($failed) {
    throw 'The routing check failed.'
}
