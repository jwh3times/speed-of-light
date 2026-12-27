# Only for an isolated, disposable GPU-backed Windows 11 VM.
[CmdletBinding()]
param([switch]$DisposableGuest)
$ErrorActionPreference = 'Stop'
if (!$DisposableGuest) { throw 'Guest only. Explicit -DisposableGuest is required.' }
$os = Get-CimInstance Win32_OperatingSystem
$machine = Get-CimInstance Win32_ComputerSystem
if ($os.ProductType -ne 1 -or [int]$os.BuildNumber -lt 22000 -or
    $machine.Model -notmatch '^(Virtual Machine|VMware Virtual Platform|VirtualBox|KVM|Standard PC.*)$') {
    throw 'Requires a recognized Windows 11 guest. Do not run on a host.'
}
$session = (Get-Process -Id $PID).SessionId
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if ($session -eq 0 -or $identity.IsSystem -or
    !([Security.Principal.WindowsPrincipal]::new($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run from an elevated interactive guest desktop'
}
$os | Format-List Caption,Version
Get-CimInstance Win32_VideoController | Format-List Name,DriverVersion,CurrentHorizontalResolution
$root = 'C:\Sol224Trial'
$name = 'Sol224Trial'
$pipe = [Guid]::NewGuid().ToString('N')
$sid = $identity.User.Value
if ((Test-Path $root) -or (Get-Service $name -ErrorAction SilentlyContinue)) { throw 'Use a fresh guest' }
New-Item -ItemType Directory -Path $root | Out-Null
icacls.exe $root /inheritance:r /grant:r '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' '*S-1-5-19:(OI)(CI)RX' "*${sid}:(OI)(CI)RX"
if ($LASTEXITCODE) { throw 'Guest directory ACL' }
New-Item -ItemType Directory -Path "$root\evidence" | Out-Null
icacls.exe "$root\evidence" /grant '*S-1-5-19:(OI)(CI)M'
if ($LASTEXITCODE) { throw 'Evidence ACL' }
# Stage the trusted offline kit away from any shared folder before SCM starts it.
Get-ChildItem -LiteralPath $PSScriptRoot -File | Where-Object {
    $_.Extension -in '.exe','.dll','.json','.dat','.bin'
} | Copy-Item -Destination $root
if ((Get-FileHash "$root\PresentMon-2.6.1-x64.exe").Hash -ne '809C339627136CB618B1C702A330045614D90BED42A9A4C74F0D817D8142845A') {
    throw 'Collector digest mismatch'
}
$binary = "$root\Trial.exe display-service $pipe $sid $session"
sc.exe create $name type= own start= demand binPath= $binary obj= 'NT AUTHORITY\LocalService'
if ($LASTEXITCODE) { throw 'Temporary guest service creation failed' }
try {
    sc.exe privs $name SeChangeNotifyPrivilege
    if ($LASTEXITCODE) { throw 'Privilege restriction failed' }
    sc.exe qprivs $name
    $config = Get-CimInstance Win32_Service -Filter "Name='$name'"
    if ($config.StartName -ne 'NT AUTHORITY\LocalService' -or $config.PathName -ne $binary) { throw 'Wrong service configuration' }
    Start-Service $name
    $broker = (Get-CimInstance Win32_Service -Filter "Name='$name'").ProcessId
    if (!$broker) { throw 'Missing service PID' }
    & "$root\Trial.exe" display-launch $pipe $broker
    $code = $LASTEXITCODE
} finally {
    $svc = Get-Service $name
    try {
        $svc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(45))
    } finally {
        $svc.Dispose()
        sc.exe delete $name
        if ($LASTEXITCODE -or (Get-Service $name -ErrorAction SilentlyContinue)) { throw 'Check guest service removal' }
    }
    Write-Output 'Temporary service removed'
    Get-Content "$root\evidence\service.txt" -ErrorAction Continue
    $sessions = logman.exe query -ets
    if ($LASTEXITCODE -or ($sessions | Select-String 'SpeedOfLight\.Prototype224')) { throw 'Check trial ETW cleanup' }
    if (Get-Process -Name Trial,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Check trial processes' }
    Write-Output 'No trial processes or traces remain'
}
if ($code -or !(Select-String -Quiet -Path "$root\evidence\service.txt" -Pattern 'ETW trial complete')) {
    throw 'Trial inconclusive. Inspect the diagnostics above.'
}
