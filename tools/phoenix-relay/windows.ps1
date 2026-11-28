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
            throw "No se encuentra la regla original de ProxiFyre $name."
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
        if ($r.Name -notin $names) { throw 'La copia tiene una regla inesperada.' }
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
        throw 'El servicio original de ProxiFyre no está activo.'
    }
    $tcp = @(Get-NetTCPConnection -OwningProcess $daemon.ProcessId -State Listen |
        Where-Object LocalAddress -eq '0.0.0.0')
    $udp = @(Get-NetUDPEndpoint -OwningProcess $daemon.ProcessId |
        Where-Object LocalAddress -eq '0.0.0.0' | Sort-Object CreationTime)
    if ($tcp.Count -ne 1 -or !$udp.Count) { throw 'No se identificaron los listeners IPv4 de ProxiFyre.' }
    if ($udp.Count -gt 1 -and $udp[0].CreationTime -eq $udp[1].CreationTime) {
        throw 'Hay dos sockets UDP con la misma hora inicial. Cierra Phoenix y repite Apply.'
    }
    @{ 'ProxiFyre (TCP-In)' = $tcp[0].LocalPort; 'ProxiFyre (UDP-In)' = $udp[0].LocalPort }
}

if ($Action -in 'Apply', 'Restore') {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    if (!$principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Abre PowerShell 7 como administrador para aplicar o restaurar el perfil.'
    }
}

if ($Action -eq 'Restore') {
    $saved = Get-Content -LiteralPath $Backup -Raw | ConvertFrom-Json -AsHashtable
    if (@($saved.Rules).Count -ne 2 -or @($saved.Rules.Name | Sort-Object -Unique).Count -ne 2) {
        throw 'La copia debe contener las dos reglas originales.'
    }
    Restore-Snapshot $saved
    Write-Host 'Se restauró el perfil original de ProxiFyre.'
    return
}

$exact = (Get-Item -LiteralPath $Executable).FullName
if ([IO.Path]::GetFileName($exact) -notin @('Discord.exe', 'DiscordCanary.exe', 'DiscordPTB.exe', 'discord-phoenix.exe', 'discord-desktop.exe')) {
    throw 'Selecciona el ejecutable real de una instalación de Phoenix o Discord.'
}
$client = Get-Content -LiteralPath $Profile -Raw | ConvertFrom-Json -AsHashtable
if (@($client.locals).Count -ne 1 -or $client.locals[0].protocol -ne 'socks' -or
    $client.locals[0].local_address -ne '127.0.0.1' -or $client.locals[0].mode -ne 'tcp_and_udp') {
    throw 'Se requiere un perfil TCP y UDP de sslocal ligado a 127.0.0.1.'
}
$port = [int]$client.locals[0].local_port
if ($port -lt 1024 -or $port -gt 65535) { throw 'Puerto SOCKS local inválido.' }

if (!$InterfaceAlias) {
    $routes = @(Find-NetRoute -RemoteIPAddress $client.server | Where-Object { $_.IPAddress })
    if ($routes.Count -ne 1) { throw 'Indica el adaptador de salida con -InterfaceAlias.' }
    $InterfaceAlias = $routes[0].InterfaceAlias
}
$addresses = @(Get-NetIPAddress -InterfaceAlias $InterfaceAlias -AddressFamily IPv4 |
    Where-Object { $_.AddressState -eq 'Preferred' -and $_.IPAddress -notmatch '^(127\.|169\.254\.)' })
if ($LocalAddress) { $addresses = @($addresses | Where-Object IPAddress -eq $LocalAddress) }
if ($addresses.Count -ne 1) { throw 'Indica una sola IPv4 activa de ese adaptador con -LocalAddress.' }
$address = $addresses[0].IPAddress

$before = Read-Snapshot
$config = $before.Config | ConvertFrom-Json -AsHashtable
$allRules = @($config.proxies | Where-Object { $_ })
$matching = $allRules.Count -eq 1 -and @($allRules[0].appNames).Count -eq 1 -and
    $allRules[0].appNames[0] -eq $exact -and $allRules[0].socks5ProxyEndpoint -eq "127.0.0.1:$port" -and
    $allRules[0].supportedProtocols -contains 'TCP' -and $allRules[0].supportedProtocols -contains 'UDP' -and
    $allRules[0].supportedAddressFamilies -contains 'IPv4'
if ($Action -eq 'Check') {
    if (!$matching) { throw 'El perfil activo no coincide con el ejecutable y proxy seleccionados.' }
    $live = Get-RedirectPorts
    foreach ($rule in $before.Rules) {
        if (@($rule.LocalPort).Count -ne 1 -or [string]$rule.LocalPort[0] -ne [string]$live[$rule.Name] -or
            $rule.LocalAddress -notcontains $address -or $rule.Interfaces -notcontains $InterfaceAlias -or
            $rule.Enabled -ne 'True') {
            throw 'El listener o el adaptador cambió. Cierra Phoenix y vuelve a ejecutar Apply.'
        }
    }
    Write-Host 'Los dos listeners activos coinciden con las reglas acotadas.'
    return
}
if ($allRules.Count -gt 1 -or ($allRules.Count -eq 1 -and
    (@($allRules[0].appNames).Count -ne 1 -or $allRules[0].appNames[0] -ne $exact))) {
    throw 'ProxiFyre tiene otro perfil. Este script evita reemplazar reglas de otros programas.'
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
    Ejecutable = $exact
    Proxy = "127.0.0.1:$port"
    Protocolos = 'TCP y UDP'
    Adaptador = $InterfaceAlias
    IPv4Local = $address
    Reglas = 'Solo los listeners TCP y UDP de ProxiFyre en el adaptador seleccionado.'
} | Format-List
if ($Action -eq 'Preview') { return }
if ($KeepRunning -and (!$matching -or !$before.WasRunning)) {
    throw 'KeepRunning solo sirve para acotar los listeners de un perfil de Phoenix TCP/UDP que ya está activo.'
}

$listeners = @(Get-NetTCPConnection -LocalAddress '127.0.0.1' -LocalPort $port -State Listen)
if ($listeners.Count -ne 1 -or (Get-Process -Id $listeners[0].OwningProcess).ProcessName -ne 'sslocal') {
    throw 'Inicia sslocal y ejecuta doctor antes de aplicar el perfil.'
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
    Write-Host "Reglas acotadas al proceso y a los puertos activos. Copia de restauración en $backupFile."
} else {
    Write-Host "Perfil aplicado. Cierra por completo el cliente y vuelve a abrirlo. Copia de restauración en $backupFile."
}
