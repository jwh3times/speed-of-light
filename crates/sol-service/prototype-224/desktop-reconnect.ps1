# Throwaway #224. Start only the standalone window we built. No GPU control API.
param([switch]$Stream,[switch]$Timing,[switch]$Extended)
$Timing = $Timing -or $Extended
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..\..\target")
$kit = Join-Path $root 'desktop224\kit'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$me = [Security.Principal.WindowsPrincipal]::new($identity)
if ($me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
    !$me.IsInRole([Security.Principal.SecurityIdentifier]::new('S-1-5-32-559'))) { throw 'Use an unelevated desktop with existing tracing rights' }
if (Get-Process -Name Trial,Reader224,Sol224Window,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Another trial is running' }
if (Get-Service Sol224Trial -ErrorAction SilentlyContinue) { throw 'Service already exists' }
function Assert-TrialTracesAbsent([string]$Phase) {
    $traces = logman.exe query -ets
    $code = $LASTEXITCODE
    $matches224 = @($traces | Select-String -SimpleMatch 'SpeedOfLight.Prototype224')
    if ($matches224.Count) {
        $matches224 | ForEach-Object { Write-Output $_.Line }
        throw "Trial trace present during $Phase"
    }
    if ($code -ne 0) {
        $traces | Select-Object -Last 3
        throw "Could not enumerate traces during $Phase (logman exit $code)"
    }
}
Assert-TrialTracesAbsent 'preflight'
$log = Join-Path $root ("desktop224\window-" + [Guid]::NewGuid().ToString('N') + ".log")
$window = Start-Process -FilePath "$root\Sol224Window.exe" -WindowStyle Normal -WorkingDirectory $root -PassThru -RedirectStandardOutput $log
try {
    $birth = $window.StartTime.ToUniversalTime().ToFileTimeUtc()
    Start-Sleep -Milliseconds 1200
    if ($window.HasExited) { throw 'The standalone window did not start' }
    $mode = if ($Stream -or $Timing) { 'display-stream' } else { 'display-reconnect' }
    $options = @()
    if ($Extended) { $options += 'extended' }
    elseif ($Timing) { $options += 'timing' }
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
    if (Get-Process -Name Trial,Reader224,Sol224Window,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Outstanding trial process' }
    if (Get-Service Sol224Trial -ErrorAction SilentlyContinue) { throw 'Check service cleanup' }
    Write-Output 'No trial service, processes or traces remain'
    if ($window.ExitCode) { throw 'Window did not confirm display advances' }
}
