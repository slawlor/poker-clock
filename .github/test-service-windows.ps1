# Real Windows Service smoke test for `poker-clock service ...`:
# install (virtual service account + firewall rules) ->
# healthcheck -> stop -> start -> uninstall, on the admin
# GitHub-hosted runner. Verifies the firewall rules and the
# service account, not just that the process runs.
param([Parameter(Mandatory = $true)][string]$Binary)

$ErrorActionPreference = "Continue"
$Bin = (Resolve-Path $Binary).Path
$HealthUrl = "http://127.0.0.1:3000/health"
$BaseDir = Join-Path $env:ProgramData "Poker Clock"
$Config = Join-Path $BaseDir "config.toml"
$LogFile = Join-Path $BaseDir "logs\poker-clock.log"

function Fail($Message) {
    Write-Host "FAIL: $Message"
    Write-Host "--- sc.exe qc PokerClock ---"
    sc.exe qc PokerClock
    Write-Host "--- log file ---"
    if (Test-Path $LogFile) { Get-Content $LogFile -Tail 30 }
    exit 1
}
function Note($Message) { Write-Host "== $Message" }

function Expect-Exit($Wanted, $Description, [string[]]$Arguments) {
    $output = & $Bin @Arguments 2>&1 | Out-String
    $got = $LASTEXITCODE
    Write-Host $output
    if ($got -ne $Wanted) { Fail "$Description`: exit $got, wanted $Wanted" }
    return $output
}

function Wait-Healthy {
    for ($i = 0; $i -lt 60; $i++) {
        & $Bin healthcheck --url $HealthUrl 2>$null | Out-Null
        if ($LASTEXITCODE -eq 0) { Write-Host "healthy: $HealthUrl"; return }
        Start-Sleep -Milliseconds 500
    }
    Fail "service never became healthy at $HealthUrl"
}

# Idempotent start: clear any leftovers from a previous run.
& $Bin service uninstall --purge 2>$null | Out-Null

Note "status before install must be exit 4"
Expect-Exit 4 "status before install" @("service", "status") | Out-Null

Note "install (virtual account, delayed auto-start, firewall)"
Expect-Exit 0 "install" @("service", "install") | Out-Null
Wait-Healthy
$status = Expect-Exit 0 "status running" @("service", "status")
if ($status -notmatch "running:\s+yes") { Fail "status does not report running" }
if ($status -notmatch "NT SERVICE\\PokerClock") {
    Fail "status does not report the virtual service account"
}

$svc = Get-CimInstance Win32_Service -Filter "Name='PokerClock'"
if (-not $svc) { Fail "Win32_Service has no PokerClock" }
Write-Host "StartName=$($svc.StartName) StartMode=$($svc.StartMode) State=$($svc.State)"
if ($svc.StartName -ne "NT SERVICE\PokerClock") {
    Fail "service account is $($svc.StartName), wanted NT SERVICE\PokerClock"
}
if ($svc.StartMode -ne "Auto") { Fail "start mode is $($svc.StartMode), wanted Auto" }
if ($svc.PSObject.Properties.Name -contains "DelayedAutoStart") {
    Write-Host "DelayedAutoStart=$($svc.DelayedAutoStart)"
    if (-not $svc.DelayedAutoStart) { Fail "delayed auto-start is not set" }
}
sc.exe qfailure PokerClock | Write-Host
if ((sc.exe qfailure PokerClock | Out-String) -notmatch "RESTART") {
    Fail "failure recovery actions do not restart the service"
}

Note "firewall rules exist for the configured ports"
$rule = netsh advfirewall firewall show rule name="Poker Clock" | Out-String
Write-Host $rule
if ($rule -notmatch "3000") { Fail "TCP firewall rule does not cover port 3000" }
$mdns = netsh advfirewall firewall show rule name="Poker Clock (mDNS)" | Out-String
Write-Host $mdns
if ($mdns -notmatch "5353") { Fail "mDNS firewall rule does not cover UDP 5353" }
# Rules are program-scoped to this binary.
$verbose = netsh advfirewall firewall show rule name="Poker Clock" verbose | Out-String
Write-Host $verbose
if ($verbose -notmatch [regex]::Escape($Bin)) {
    Fail "TCP firewall rule is not program-scoped to $Bin"
}
# ProgramData layout ACLs are hardened: no BUILTIN\Users access
# to the config/data dirs, virtual account present.
foreach ($dir in @($BaseDir, (Join-Path $BaseDir "data"), (Join-Path $BaseDir "logs"))) {
    $acl = icacls $dir | Out-String
    Write-Host $acl
    if ($acl -match "BUILTIN\\Users") { Fail "ACL on $dir still grants BUILTIN\Users" }
    if ($acl -notmatch "NT SERVICE\\PokerClock") {
        Fail "ACL on $dir does not grant the virtual service account"
    }
}

if (-not (Test-Path $LogFile)) { Fail "log file not created: $LogFile" }
if ((Get-Content $LogFile -Raw) -notmatch "config:") {
    Fail "log file has no startup lines"
}

Note "reinstall preserves an edited config"
Add-Content $Config "# smoke marker"
Expect-Exit 0 "reinstall" @("service", "install") | Out-Null
if ((Get-Content $Config -Raw) -notmatch "smoke marker") {
    Fail "reinstall overwrote the config"
}
Wait-Healthy

Note "second instance on the same DB is refused"
$errFile = Join-Path $env:TEMP "poker-clock-second-instance.err"
$proc = Start-Process $Bin -ArgumentList "serve --config `"$Config`"" `
    -PassThru -NoNewWindow -RedirectStandardError $errFile `
    -RedirectStandardOutput (Join-Path $env:TEMP "poker-clock-second-instance.out")
if (-not $proc.WaitForExit(10000)) {
    $proc.Kill()
    Fail "second instance unexpectedly started"
}
if ($proc.ExitCode -eq 0) { Fail "second instance exited 0" }
if ((Get-Content $errFile -Raw) -notmatch "already using") {
    Fail "second-instance error unclear: $(Get-Content $errFile -Raw)"
}

Expect-Exit 0 "stop" @("service", "stop") | Out-Null
Expect-Exit 3 "status stopped" @("service", "status") | Out-Null
Expect-Exit 0 "start" @("service", "start") | Out-Null
Wait-Healthy
Expect-Exit 0 "status running again" @("service", "status") | Out-Null

Expect-Exit 0 "uninstall" @("service", "uninstall") | Out-Null
Expect-Exit 4 "status after uninstall" @("service", "status") | Out-Null
$rule = netsh advfirewall firewall show rule name="Poker Clock" | Out-String
Write-Host $rule
if ($rule -match "LocalPort") { Fail "uninstall left the TCP firewall rule" }
$mdns = netsh advfirewall firewall show rule name="Poker Clock (mDNS)" | Out-String
if ($mdns -match "LocalPort") { Fail "uninstall left the mDNS firewall rule" }
if (-not (Test-Path $Config)) { Fail "uninstall deleted the config without --purge" }
if (-not (Test-Path (Join-Path $BaseDir "data\poker-clock.db"))) {
    Fail "uninstall deleted the database without --purge"
}

Expect-Exit 0 "uninstall --purge" @("service", "uninstall", "--purge") | Out-Null
if (Test-Path $BaseDir) { Fail "--purge left $BaseDir" }

Note "install --no-start registers without starting"
Expect-Exit 0 "install --no-start" @("service", "install", "--no-start") | Out-Null
Expect-Exit 3 "status installed-not-running" @("service", "status") | Out-Null
Expect-Exit 0 "start after --no-start" @("service", "start") | Out-Null
Wait-Healthy
Expect-Exit 0 "final uninstall --purge" @("service", "uninstall", "--purge") | Out-Null
if (Test-Path $BaseDir) { Fail "final --purge left $BaseDir" }

Note "Windows Service smoke test passed"
