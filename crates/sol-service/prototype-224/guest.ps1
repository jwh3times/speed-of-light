# Disposable GitHub Windows VM only. No product service, driver, user or group changes.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or $env:GITHUB_REF -ne 'refs/heads/prototype/224-presentmon') {
    throw 'Requires the isolated prototype job'
}
$root = 'C:\Sol224Trial'
$name = 'Sol224Trial'
$pipe = 'SOL224-' + [Guid]::NewGuid().ToString('N')
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$session = (Get-Process -Id $PID).SessionId
Get-CimInstance Win32_OperatingSystem | Format-List Caption,Version
Get-CimInstance Win32_VideoController | Format-List Name,DriverVersion
if ((Test-Path $root) -or (Get-Service $name -ErrorAction SilentlyContinue)) { throw 'Guest already in use' }
New-Item -ItemType Directory -Path $root, "$root\evidence", "$root\client" | Out-Null
icacls.exe $root /inheritance:r /grant:r '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' '*S-1-5-19:(OI)(CI)RX' "*${sid}:(OI)(CI)RX"
if ($LASTEXITCODE) { throw 'Guest directory ACL' }
icacls.exe "$root\evidence" /grant '*S-1-5-19:(OI)(CI)M'
if ($LASTEXITCODE) { throw 'Evidence ACL' }
icacls.exe "$root\client" /grant "*${sid}:(OI)(CI)M"
if ($LASTEXITCODE) { throw 'Client ACL' }

Set-Location -LiteralPath $PSScriptRoot
dotnet --version
dotnet build "$PSScriptRoot\Trial.csproj" --nologo -o $root
if ($LASTEXITCODE) { throw 'Build failed' }
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Visual C++ required' }
Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
cl.exe /nologo /EHsc /MT /LD Warp.cpp d3d11.lib user32.lib /link /OUT:C:\Sol224Trial\Warp.dll
if ($LASTEXITCODE) { throw 'WARP workload build failed' }
$file = "$root\PresentMon-2.6.1-x64.exe"
Invoke-WebRequest 'https://github.com/GameTechDev/PresentMon/releases/download/v2.6.1/PresentMon-2.6.1-x64.exe' -OutFile $file
if ((Get-FileHash $file).Hash -ne '809C339627136CB618B1C702A330045614D90BED42A9A4C74F0D817D8142845A') {
    throw 'Collector digest mismatch'
}
$binary = "$root\Trial.exe guest-broker $pipe $sid $session"
sc.exe create $name type= own start= demand binPath= $binary obj= 'NT AUTHORITY\LocalService'
if ($LASTEXITCODE) { throw 'Could not create temporary guest service' }
try {
    sc.exe privs $name SeChangeNotifyPrivilege
    if ($LASTEXITCODE) { throw 'Could not strip privileges' }
    sc.exe qprivs $name
    $config = Get-CimInstance Win32_Service -Filter "Name='$name'"
    if ($config.StartName -ne 'NT AUTHORITY\LocalService' -or $config.PathName -ne $binary) { throw 'Wrong service configuration' }
    sc.exe start $name
    if ($LASTEXITCODE) { throw 'Broker start failed' }
    & "$root\Trial.exe" guest-launch $pipe
    $clientCode = $LASTEXITCODE
    Write-Output "Client exit=$clientCode"
} finally {
    $svc = Get-Service $name
    $svc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(45))
    $svc.Dispose()
    sc.exe delete $name
    if ($LASTEXITCODE -or (Get-Service $name -ErrorAction SilentlyContinue)) { throw 'Service not removed' }
    Write-Output 'Temporary service removed'
    Get-Content "$root\client\client.txt","$root\evidence\service.txt" -ErrorAction Continue
    if (Get-Process -Name Trial,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Process survived' }
    $sessions = logman.exe query -ets
    if ($LASTEXITCODE) { $sessions | Select-Object -Last 3 }
    $sessions | Select-String 'SpeedOfLight.Prototype224'
    if ($LASTEXITCODE -or ($sessions | Select-String 'SpeedOfLight.Prototype224')) { throw 'Check ETW cleanup' }
    Write-Output 'No collector, broker, client or trial traces remain'
}
if ($clientCode -or !(Select-String -Quiet -Path "$root\evidence\service.txt" -Pattern 'ETW trial complete')) {
    throw 'Restricted ETW trial inconclusive'
}
