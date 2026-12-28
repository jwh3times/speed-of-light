# Throwaway #224. Start only the standalone window we built. No GPU control API.
param([switch]$Stream,[switch]$Timing,[switch]$Extended,[switch]$WakeDisplay,[switch]$DisplayOnly,[switch]$Rally,
    [ValidateSet('wait','during')][string]$FlushMode,
    [ValidateSet('ack0','fixed0','ack200','fixed200','ack300','fixed300')][string]$Schedule)
if ($FlushMode -and !$Schedule) { throw 'Specify a schedule for the flush comparison' }
if ($DisplayOnly -and !$FlushMode) { throw 'DisplayOnly requires the instrumented comparison' }
if ($Schedule -and $Extended) { throw 'Schedule uses eight batches per stream' }
$Timing = $Timing -or $Extended -or $Schedule
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..\..\target")
$kit = Join-Path $root 'desktop224\kit'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$me = [Security.Principal.WindowsPrincipal]::new($identity)
if ($me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
    !$me.IsInRole([Security.Principal.SecurityIdentifier]::new('S-1-5-32-559'))) { throw 'Use an unelevated desktop with existing tracing rights' }
if (Get-Process -Name Trial,Reader224,Sol224Window,Sol224Game,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Another trial is running' }
if (Get-Service Sol224Trial -ErrorAction SilentlyContinue) { throw 'Service already exists' }
function Assert-TrialTracesAbsent([string]$Phase) {
    foreach ($attempt in 1..3) {
        $traces = logman.exe query -ets
        $code = $LASTEXITCODE
        $matches224 = @($traces | Select-String -SimpleMatch 'SpeedOfLight.Prototype224')
        if ($matches224.Count) {
            $matches224 | ForEach-Object { Write-Output $_.Line }
            throw "Trial trace present during $Phase"
        }
        if ($code -eq 0) { return }
        if ($code -ne -2147020696 -or $attempt -eq 3) {
            $traces | Select-Object -Last 3
            throw "Could not enumerate traces during $Phase (logman exit $code)"
        }
        Write-Warning "Incomplete enumeration during $Phase (0x80071068). Rechecking."
        Start-Sleep -Milliseconds 500
    }
}
Assert-TrialTracesAbsent 'preflight'
if ($WakeDisplay) {
    & "$kit\Trial.exe" display-awake
    if ($LASTEXITCODE) { throw 'Display request failed' }
    Start-Sleep -Seconds 2
}
$log = Join-Path $root ("desktop224\window-" + [Guid]::NewGuid().ToString('N') + ".log")
$target = if ($Rally) { "$kit\Sol224Game.exe" } else { "$root\Sol224Window.exe" }
if ($Rally -and (Get-FileHash $target).Hash -ne [IO.File]::ReadAllText("$target.sha256")) { throw 'Game build changed' }
$window = Start-Process -FilePath $target -WindowStyle Normal -WorkingDirectory $root -PassThru -RedirectStandardOutput $log
try {
    $birth = $window.StartTime.ToUniversalTime().ToFileTimeUtc()
    Start-Sleep -Milliseconds 1200
    if ($window.HasExited) { throw 'The standalone window did not start' }
    $mode = if ($Stream -or $Timing) { 'display-stream' } else { 'display-reconnect' }
    $options = @()
    if ($Schedule) { $options += $Schedule.ToLowerInvariant() }
    elseif ($Extended) { $options += 'extended' }
    elseif ($Timing) { $options += 'timing' }
    if ($FlushMode) { $options += $FlushMode.ToLowerInvariant() }
    if ($DisplayOnly) { $options += 'displayonly' }
    & "$kit\Trial.exe" $mode $window.Id $birth @options
    $code = $LASTEXITCODE
    if ($code) { throw "Comparison failed ($code)" }
    if (($Stream -or $Timing) -and !$window.HasExited) { throw 'Expected the test window to exit during capture' }
} finally {
    if (!$window.HasExited) { [void]$window.CloseMainWindow() }
    if (!$window.WaitForExit(102000)) { throw 'Standalone workload timeout' }
    Get-Content -LiteralPath $log
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ((Get-Process -Name Reader224,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) -and $timer.Elapsed.TotalSeconds -lt 17) { Start-Sleep -Milliseconds 250 }
    Assert-TrialTracesAbsent 'cleanup'
    if (Get-Process -Name Trial,Reader224,Sol224Window,Sol224Game,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Outstanding trial process' }
    if (Get-Service Sol224Trial -ErrorAction SilentlyContinue) { throw 'Check service cleanup' }
    Write-Output 'No trial service, processes or traces remain'
    if ($window.ExitCode) { throw 'Window did not confirm display advances' }
}
