#requires -Version 7.0
param(
    [ValidateSet('Preview','Apply','Check','Restore')][string]$Action = 'Preview',
    [string]$Executable = (Join-Path $env:LOCALAPPDATA 'DiscordPhoenix\app\Discord.exe'),
    [string]$Profile = (Join-Path $PSScriptRoot 'private\client.json'),
    [string]$InterfaceAlias,
    [string]$LocalAddress,
    [string]$Backup,
    [switch]$KeepRunning
)
$ErrorActionPreference = 'Stop'
$base = Join-Path $env:ProgramFiles 'ProxiFyre'
$configPath = Join-Path $base 'app-config.json'
$proxyExe = Join-Path $base 'ProxiFyre.exe'
$service = 'ProxiFyreService'
$names = @('ProxiFyre (TCP-In)', 'ProxiFyre (UDP-In)')
if (!$Backup) { $Backup = Join-Path (Split-Path -Parent ([IO.Path]::GetFullPath($Profile))) 'windows-before.json' }

function Get-RelayRules {
    foreach ($name in $names) {
        $rule = @(Get-NetFirewallRule -DisplayName $name)
        if ($rule.Count -ne 1 -or ($rule[0] | Get-NetFirewallApplicationFilter).Program -ne $proxyExe -or
            $rule[0].Direction -ne 'Inbound' -or $rule[0].Action -ne 'Allow') {
            throw "Could not find the original ProxiFyre rule $name."
        }
        $rule[0]
    }
}

function Read-Snapshot {
    $rules = foreach ($rule in (Get-RelayRules)) {
        $filter = $rule | Get-NetFirewallAddressFilter
        $iface = @((($rule | Get-NetFirewallInterfaceFilter).InterfaceAlias) | Where-Object { $_ })
        if (!$iface.Count) { $iface = @('Any') }
        @{
            Name = $rule.DisplayName
            LocalAddress = @($filter.LocalAddress)
            RemoteAddress = @($filter.RemoteAddress)
            Interfaces = $iface
            Edge = [string]$rule.EdgeTraversalPolicy
            Enabled = [string]$rule.Enabled
            LocalPort = @(($rule | Get-NetFirewallPortFilter).LocalPort)
        }
    }
    @{ Config = [IO.File]::ReadAllText($configPath); Rules = @($rules); WasRunning = (Get-Service $service).Status -eq 'Running' }
}

function Restore-Snapshot($saved, [switch]$PreserveService) {
    $null = Get-RelayRules
    if (!$PreserveService) {
        Stop-Service -Name $service
        [IO.File]::WriteAllText($configPath, $saved.Config)
    }
    foreach ($r in $saved.Rules) {
        if ($r.Name -notin $names) { throw 'The backup contains an unexpected rule.' }
        $rule = Get-NetFirewallRule -DisplayName $r.Name
        $rule | Set-NetFirewallRule -InterfaceAlias ([string[]]$r.Interfaces) -EdgeTraversalPolicy $r.Edge -Enabled $r.Enabled
        $rule | Get-NetFirewallAddressFilter | Set-NetFirewallAddressFilter -LocalAddress ([string[]]$r.LocalAddress) -RemoteAddress ([string[]]$r.RemoteAddress)
        $rule | Get-NetFirewallPortFilter | Set-NetFirewallPortFilter -LocalPort ([string[]]$r.LocalPort)
    }
    if (!$PreserveService -and $saved.WasRunning) { Start-Service -Name $service }
}

function Get-RedirectPorts {
    $daemon = Get-CimInstance Win32_Service -Filter "Name='$service'"
    $pathPattern = '^"?' + [regex]::Escape($proxyExe) + '(?:"|\s|$)'
    if (!$daemon -or !$daemon.ProcessId -or $daemon.PathName -notmatch $pathPattern) {
        throw 'The original ProxiFyre service is not running.'
    }
    $tcp = @(Get-NetTCPConnection -OwningProcess $daemon.ProcessId -State Listen |
        Where-Object LocalAddress -eq '0.0.0.0')
    $udp = @(Get-NetUDPEndpoint -OwningProcess $daemon.ProcessId |
        Where-Object LocalAddress -eq '0.0.0.0' | Sort-Object CreationTime)
    if ($tcp.Count -ne 1 -or !$udp.Count) { throw 'Could not identify the ProxiFyre IPv4 listeners.' }
    if ($udp.Count -gt 1 -and $udp[0].CreationTime -eq $udp[1].CreationTime) {
        throw 'Two UDP sockets have the same creation time. Close Phoenix and run Apply again.'
    }
    @{ 'ProxiFyre (TCP-In)' = $tcp[0].LocalPort; 'ProxiFyre (UDP-In)' = $udp[0].LocalPort }
}

if ($Action -in 'Apply', 'Restore') {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    if (!$principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Open PowerShell 7 as administrator to apply or restore the profile.'
    }
}

if ($Action -eq 'Restore') {
    $saved = Get-Content -LiteralPath $Backup -Raw | ConvertFrom-Json -AsHashtable
    if (@($saved.Rules).Count -ne 2 -or @($saved.Rules.Name | Sort-Object -Unique).Count -ne 2) {
        throw 'The backup must contain both original rules.'
    }
    Restore-Snapshot $saved
    Write-Host 'The original ProxiFyre profile was restored.'
    return
}

$exact = (Get-Item -LiteralPath $Executable).FullName
if ([IO.Path]::GetFileName($exact) -notin @('Discord.exe', 'DiscordCanary.exe', 'DiscordPTB.exe', 'discord-phoenix.exe', 'discord-desktop.exe')) {
    throw 'Select the actual executable from a Phoenix or Discord installation.'
}
$client = Get-Content -LiteralPath $Profile -Raw | ConvertFrom-Json -AsHashtable
if (@($client.locals).Count -ne 1 -or $client.locals[0].protocol -ne 'socks' -or
    $client.locals[0].local_address -ne '127.0.0.1' -or $client.locals[0].mode -ne 'tcp_and_udp') {
    throw 'An sslocal profile bound to 127.0.0.1 with TCP and UDP enabled is required.'
}
$port = [int]$client.locals[0].local_port
if ($port -lt 1024 -or $port -gt 65535) { throw 'Invalid local SOCKS port.' }

if (!$InterfaceAlias) {
    $routes = @(Find-NetRoute -RemoteIPAddress $client.server | Where-Object { $_.IPAddress })
    if ($routes.Count -ne 1) { throw 'Specify the outbound adapter with -InterfaceAlias.' }
    $InterfaceAlias = $routes[0].InterfaceAlias
}
$addresses = @(Get-NetIPAddress -InterfaceAlias $InterfaceAlias -AddressFamily IPv4 |
    Where-Object { $_.AddressState -eq 'Preferred' -and $_.IPAddress -notmatch '^(127\.|169\.254\.)' })
if ($LocalAddress) { $addresses = @($addresses | Where-Object IPAddress -eq $LocalAddress) }
if ($addresses.Count -ne 1) { throw 'Specify one active IPv4 address on that adapter with -LocalAddress.' }
$address = $addresses[0].IPAddress

$before = Read-Snapshot
$config = $before.Config | ConvertFrom-Json -AsHashtable
$allRules = @($config.proxies | Where-Object { $_ })
$matching = $allRules.Count -eq 1 -and @($allRules[0].appNames).Count -eq 1 -and
    $allRules[0].appNames[0] -eq $exact -and $allRules[0].socks5ProxyEndpoint -eq "127.0.0.1:$port" -and
    $allRules[0].supportedProtocols -contains 'TCP' -and $allRules[0].supportedProtocols -contains 'UDP' -and
    $allRules[0].supportedAddressFamilies -contains 'IPv4'
if ($Action -eq 'Check') {
    if (!$matching) { throw 'The active profile does not match the selected executable and proxy.' }
    $live = Get-RedirectPorts
    foreach ($rule in $before.Rules) {
        if (@($rule.LocalPort).Count -ne 1 -or [string]$rule.LocalPort[0] -ne [string]$live[$rule.Name] -or
            $rule.LocalAddress -notcontains $address -or $rule.Interfaces -notcontains $InterfaceAlias -or
            $rule.Enabled -ne 'True') {
            throw 'The listener or adapter changed. Close Phoenix and run Apply again.'
        }
    }
    Write-Host 'Both active listeners match the scoped firewall rules.'
    return
}
if ($allRules.Count -gt 1 -or ($allRules.Count -eq 1 -and
    (@($allRules[0].appNames).Count -ne 1 -or $allRules[0].appNames[0] -ne $exact))) {
    throw 'ProxiFyre already has a profile for other applications. Create a separate profile.'
}
$config.proxies = @(@{
    id = 'phoenix-relay'
    appNames = @($exact)
    socks5ProxyEndpoint = "127.0.0.1:$port"
    socks5Transport = 'TCP'
    supportedProtocols = @('TCP', 'UDP')
    supportedAddressFamilies = @('IPv4')
})
$config.dns = @{ mode = 'Direct' }
$config.bypassLan = $true
[pscustomobject]@{
    Executable = $exact
    Proxy = "127.0.0.1:$port"
    Protocols = 'TCP and UDP'
    Adapter = $InterfaceAlias
    LocalIPv4 = $address
    Rules = 'ProxiFyre TCP and UDP listeners on the selected adapter only.'
} | Format-List
if ($Action -eq 'Preview') { return }
if ($KeepRunning -and (!$matching -or !$before.WasRunning)) {
    throw 'KeepRunning requires an active Phoenix profile with TCP and UDP enabled.'
}

$listeners = @(Get-NetTCPConnection -LocalAddress '127.0.0.1' -LocalPort $port -State Listen)
if ($listeners.Count -ne 1 -or (Get-Process -Id $listeners[0].OwningProcess).ProcessName -ne 'sslocal') {
    throw 'Start sslocal and run doctor before applying the profile.'
}
$backupFile = [IO.Path]::GetFullPath($Backup)
if (!(Test-Path -LiteralPath $backupFile)) {
    $null = New-Item -ItemType Directory -Path (Split-Path -Parent $backupFile) -Force
    $backupText = $before | ConvertTo-Json -Depth 12
    $out = [IO.File]::Open($backupFile, [IO.FileMode]::CreateNew)
    try {
        $body = [Text.Encoding]::UTF8.GetBytes($backupText)
        $out.Write($body, 0, $body.Length)
    } finally { $out.Dispose() }
}
try {
    if (!$KeepRunning) {
        Stop-Service -Name $service
        [IO.File]::WriteAllText($configPath, ($config | ConvertTo-Json -Depth 12))
        Start-Service -Name $service
        (Get-Service $service).WaitForStatus('Running', [TimeSpan]::FromSeconds(12))
    }
    $bound = $null
    for ($attempt = 0; $attempt -lt 8 -and !$bound; $attempt++) {
        try { $bound = Get-RedirectPorts }
        catch {
            if ($attempt -eq 7) { throw }
            Start-Sleep -Milliseconds 400
        }
    }
    foreach ($rule in (Get-RelayRules)) {
        $rule | Set-NetFirewallRule -InterfaceAlias $InterfaceAlias -Enabled True -EdgeTraversalPolicy Block
        $rule | Get-NetFirewallPortFilter | Set-NetFirewallPortFilter -LocalPort $bound[$rule.DisplayName]
        $rule | Get-NetFirewallAddressFilter | Set-NetFirewallAddressFilter -LocalAddress $address -RemoteAddress Any
    }
} catch {
    Restore-Snapshot $before -PreserveService:$KeepRunning
    throw
}
if ($KeepRunning) {
    Write-Host "Rules are scoped to the process and its active ports. Backup saved to $backupFile."
} else {
    Write-Host "Profile applied. Quit the client completely and reopen it. Backup saved to $backupFile."
}
