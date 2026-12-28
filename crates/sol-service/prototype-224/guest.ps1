# Disposable GitHub Windows VM only. No product service, driver, user or group changes.
param([ValidateSet('viewer-display','viewer-presents','display','presents','crash-display','crash-presents','owned-display','owned-presents','owner-display','owner-presents','rescue-display','rescue-presents','gap-display','gap-presents')][string]$Loss)
$viewer = $Loss -in 'viewer-display','viewer-presents'
$gap = $Loss -in 'gap-display','gap-presents'
$rescue = $gap -or $Loss -in 'rescue-display','rescue-presents'
$owner = $rescue -or $Loss -in 'owner-display','owner-presents'
$owned = $Loss -in 'owned-display','owned-presents'
$crash = $Loss -in 'crash-display','crash-presents'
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
if ($viewer -or $owned -or $owner) { & "$PSScriptRoot\build-reader.ps1" }
cl.exe /nologo /EHsc /MT /LD Warp.cpp d3d11.lib user32.lib /link /OUT:C:\Sol224Trial\Warp.dll
if ($LASTEXITCODE) { throw 'WARP workload build failed' }
if ($Loss) {
    cl.exe /nologo /EHsc /MT /LD Group.cpp /link /OUT:C:\Sol224Trial\Group224.dll
    if ($LASTEXITCODE) { throw 'Collector group build failed' }
    $pipe = [Guid]::NewGuid().ToString('N')
    Set-Content -LiteralPath "$root\disposable.txt" -Value "$pipe $Loss" -NoNewline -Encoding ascii
}
$file = "$root\PresentMon-2.6.1-x64.exe"
Invoke-WebRequest 'https://github.com/GameTechDev/PresentMon/releases/download/v2.6.1/PresentMon-2.6.1-x64.exe' -OutFile $file
if ((Get-FileHash $file).Hash -ne '809C339627136CB618B1C702A330045614D90BED42A9A4C74F0D817D8142845A') {
    throw 'Collector digest mismatch'
}
$binary = "$root\Trial.exe guest-broker $pipe $sid $session"
if ($Loss) { $binary += " $Loss" }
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
    if ($owner) {
        $started = Get-Service $name
        try {
            $started.WaitForStatus('Running',[TimeSpan]::FromSeconds(8))
            $launcher = Start-Process -FilePath "$root\Trial.exe" -WorkingDirectory $root -WindowStyle Hidden -PassThru -ArgumentList @('guest-launch',$pipe,'owner') -RedirectStandardOutput "$root\launcher.txt" -RedirectStandardError "$root\errors.txt"
            $started.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(14))
            if (!(Test-Path -LiteralPath "$root\evidence\exit")) { throw 'Missing observer confirmation' }
            Start-Sleep -Milliseconds 5500
            sc.exe start $name
            if ($LASTEXITCODE) { throw 'Broker restart failed' }
            Write-Output 'Restarted the same service after controller loss'
            if (!$launcher.WaitForExit(30000)) { throw 'Client launcher timeout' }
            $clientCode = $launcher.ExitCode
        } finally { $started.Dispose() }
    } else {
        if ($viewer) { & "$root\Trial.exe" guest-launch $pipe viewer }
        elseif ($crash -or $owned) { & "$root\Trial.exe" guest-launch $pipe crash }
        elseif ($Loss) { & "$root\Trial.exe" guest-launch $pipe loss }
        else { & "$root\Trial.exe" guest-launch $pipe }
        $clientCode = $LASTEXITCODE
    }
    Write-Output "Client exit=$clientCode"
} finally {
    $svc = Get-Service $name
    $svc.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(45))
    $svc.Dispose()
    sc.exe delete $name
    if ($LASTEXITCODE -or (Get-Service $name -ErrorAction SilentlyContinue)) { throw 'Service not removed' }
    Write-Output 'Temporary service removed'
    Get-Content "$root\client\client.txt","$root\evidence\service.txt" -ErrorAction Continue
    if ($owner) {
        if ($rescue) { Get-Content "$root\evidence\helper.txt" -ErrorAction Continue }
        Get-Content "$root\evidence\witness.txt","$root\launcher.txt","$root\errors.txt" -ErrorAction Continue
    } elseif ($Loss -and !$crash -and !$owned -and !$viewer) {
        Get-Content "$root\evidence\$Loss.txt","$root\evidence\witness.txt" -ErrorAction Continue
    }
    if (Get-Process -Name Trial,Reader224,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Process survived' }
    $sessions = logman.exe query -ets
    if ($LASTEXITCODE) { $sessions | Select-Object -Last 3 }
    $sessions | Select-String 'SpeedOfLight.Prototype224'
    if ($LASTEXITCODE) { throw 'Cannot enumerate sessions' }
    $left = @($sessions | Select-String -SimpleMatch 'SpeedOfLight.Prototype224')
    if (($crash -or $owner) -and $clientCode -eq 42 -and $left.Count -eq 1) {
        Write-Output '::warning::The primary ETW session outlived its controller. Discard the isolated guest.'
    } elseif ($left.Count -or (($crash -or $owner) -and $clientCode -eq 42)) {
        throw 'Inconsistent ETW cleanup evidence'
    } else {
        Write-Output 'No collector, broker, client or trial traces remain'
    }
}
if ($owner) {
    if ($gap -and !(Select-String -Quiet -Path "$root\evidence\helper.txt" -Pattern 'Decision replay complete, no stop sent')) {
        throw 'Missing in-memory replay'
    }
    if ($rescue -and ($clientCode -ne 0 -or
        !(Select-String -Quiet -Path "$root\evidence\helper.txt" -Pattern 'Stale cleanup refused') -or
        !(Select-String -Quiet -Path "$root\evidence\service.txt" -Pattern 'Restart refused replacement') -or
        !(Select-String -Quiet -Path "$root\evidence\witness.txt" -Pattern 'Replacement completed normally') -or
        !(Select-String -Quiet -Path "$root\client\client.txt" -Pattern 'Restart preflight returned occupied, zero samples'))) {
        throw 'Restricted helper cleanup evidence incomplete'
    }
    if ($clientCode -notin 0,42 -or !(Select-String -Quiet -Path "$root\evidence\witness.txt" -Pattern 'Owner loss confirmed') -or
        !(Select-String -Quiet -Path "$root\client\client.txt" -Pattern 'Broker lost, zero samples') -or
        !(Select-String -Quiet -Path "$root\client\client.txt" -Pattern 'Restart preflight returned')) {
        throw 'Controller crash evidence incomplete'
    }
} elseif ($viewer) {
    if ($clientCode -or !(Select-String -Quiet -Path "$root\evidence\service.txt" -Pattern 'Viewer trial complete, independent capture unchanged') -or
        !(Select-String -Quiet -Path "$root\client\client.txt" -Pattern 'Confirmed stop before fresh request and completion')) {
        throw 'Viewer trial incomplete'
    }
} elseif ($owned) {
    if ($clientCode -or !(Select-String -Quiet -Path "$root\evidence\service.txt" -Pattern 'Service ownership confirmed') -or
        !(Select-String -Quiet -Path "$root\client\client.txt" -Pattern 'Collector unavailable, zero samples')) {
        throw 'Service-owned trace evidence incomplete'
    }
} elseif ($crash) {
    if ($clientCode -notin 0,42 -or !(Select-String -Quiet -Path "$root\evidence\service.txt" -Pattern 'Crash observation complete') -or
        !(Select-String -Quiet -Path "$root\client\client.txt" -Pattern 'Collector unavailable, zero samples')) {
        throw 'Collector crash evidence incomplete'
    }
} elseif ($Loss) {
    if ($clientCode -or !(Select-String -Quiet -Path "$root\evidence\witness.txt" -Pattern 'Joint loss confirmed') -or
        !(Select-String -Quiet -Path "$root\client\client.txt" -Pattern 'Broker lost, zero samples')) {
        throw 'Joint loss was not established'
    }
} elseif ($clientCode -or !(Select-String -Quiet -Path "$root\evidence\service.txt" -Pattern 'ETW trial complete')) {
    throw 'Restricted ETW trial inconclusive'
}
