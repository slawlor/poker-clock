# Real MSI install cycle on the Windows runner: silent install
# with the service feature (default), verify binary/service/
# firewall/shortcut/PATH, silent uninstall (service + firewall
# deregistered, data preserved), reinstall without the service
# feature, uninstall again.
# Usage: test-installer-windows.ps1 <dist-dir>
$ErrorActionPreference = 'Stop'

$dist = $args[0]
$msi = (Get-ChildItem "$dist\poker-clock-*-windows-x86_64.msi").FullName
Write-Host "testing $msi"
$installDir = "$env:ProgramFiles\Poker Clock"
$exe = "$installDir\poker-clock.exe"
$dataDir = "$env:ProgramData\Poker Clock"

function Invoke-MsiExec([string[]]$MsiArgs, [string]$What) {
    $log = "$env:RUNNER_TEMP\msi-$What.log"
    $proc = Start-Process msiexec.exe -ArgumentList (@($MsiArgs) + @('/qn', '/norestart', '/l*v', $log)) -Wait -PassThru
    if ($proc.ExitCode -ne 0) {
        Get-Content $log -Tail 100
        throw "msiexec $What failed with exit code $($proc.ExitCode)"
    }
}

function Assert([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "assertion failed: $Message" }
}

# --- Install with defaults (service feature on) ---
Invoke-MsiExec @('/i', $msi) 'install'
Assert (Test-Path $exe) 'binary installed'
Assert (Test-Path "$installDir\README.md") 'README installed'
& $exe version
if ($LASTEXITCODE -ne 0) { throw 'installed binary version failed' }

$service = Get-Service -Name PokerClock -ErrorAction SilentlyContinue
Assert ($null -ne $service) 'PokerClock service registered'
for ($i = 0; $i -lt 30 -and $service.Status -ne 'Running'; $i++) {
    Start-Sleep -Seconds 1
    $service.Refresh()
}
Assert ($service.Status -eq 'Running') "service running (status: $($service.Status))"

$healthy = $false
for ($i = 0; $i -lt 30; $i++) {
    & $exe healthcheck
    if ($LASTEXITCODE -eq 0) { $healthy = $true; break }
    Start-Sleep -Seconds 1
}
Assert $healthy 'healthcheck against the installed service'

Assert ($null -ne (Get-NetFirewallRule -DisplayName 'Poker Clock' -ErrorAction SilentlyContinue)) 'firewall rule present'
# All-users Start Menu is the intent (ALLUSERS=1); accept the
# installing user's Start Menu too — the shortcut component's
# HKCU keypath (required by ICE38/43/57) can pull it per-user.
$shortcutCandidates = @(
    "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\Poker Clock\Poker Clock.lnk",
    "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Poker Clock\Poker Clock.lnk"
)
$shortcut = $shortcutCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($null -eq $shortcut) {
    Write-Host 'shortcut not in expected locations; searching Start Menu trees:'
    foreach ($root in @("$env:ProgramData\Microsoft\Windows\Start Menu",
                        "$env:APPDATA\Microsoft\Windows\Start Menu")) {
        Get-ChildItem $root -Recurse -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -like '*Poker*' } |
            ForEach-Object { Write-Host "  found: $($_.FullName)" }
    }
    Get-ItemProperty 'HKCU:\Software\Poker Clock' -ErrorAction SilentlyContinue |
        Format-List | Out-String | Write-Host
}
Assert ($null -ne $shortcut) 'Start Menu shortcut present'
Write-Host "shortcut: $shortcut"
$machinePath = [Environment]::GetEnvironmentVariable('Path', 'Machine')
Assert ($machinePath -like "*$installDir*") 'install folder on system PATH'

# Marker in the data directory: uninstall must preserve it.
New-Item -ItemType Directory -Force -Path "$dataDir\data" | Out-Null
Set-Content "$dataDir\data\ci-marker" 'marker'

# --- Modify: removing the WindowsService feature deregisters ---
Invoke-MsiExec @('/i', $msi, 'REMOVE=WindowsService') 'remove-service-feature'
Assert (Test-Path $exe) 'binary still installed after feature removal'
Assert ($null -eq (Get-Service -Name PokerClock -ErrorAction SilentlyContinue)) 'service deregistered on feature removal'
Assert ($null -eq (Get-NetFirewallRule -DisplayName 'Poker Clock' -ErrorAction SilentlyContinue)) 'firewall rule removed on feature removal'
# Re-add the feature for the uninstall cycle below.
Invoke-MsiExec @('/i', $msi, 'ADDLOCAL=WindowsService') 'readd-service-feature'
$service = Get-Service -Name PokerClock -ErrorAction SilentlyContinue
Assert ($null -ne $service) 'service re-registered when feature re-added'

# --- Uninstall: files/service/firewall gone, data kept ---
Invoke-MsiExec @('/x', $msi) 'uninstall'
Assert (-not (Test-Path $exe)) 'binary removed'
Assert ($null -eq (Get-Service -Name PokerClock -ErrorAction SilentlyContinue)) 'service deregistered'
Assert ($null -eq (Get-NetFirewallRule -DisplayName 'Poker Clock' -ErrorAction SilentlyContinue)) 'firewall rule removed'
Assert (Test-Path "$dataDir\data\ci-marker") 'data preserved after uninstall'

# --- Reinstall without the service feature ---
Invoke-MsiExec @('/i', $msi, 'ADDLOCAL=Application,PathFeature') 'install-noservice'
Assert (Test-Path $exe) 'binary installed (no-service)'
Assert ($null -eq (Get-Service -Name PokerClock -ErrorAction SilentlyContinue)) 'service not registered when feature deselected'
Invoke-MsiExec @('/x', $msi) 'uninstall-noservice'
Assert (-not (Test-Path $exe)) 'binary removed (no-service)'

Write-Host 'MSI install/uninstall cycles OK'
