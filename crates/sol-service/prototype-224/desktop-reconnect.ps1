# Throwaway #224. Start only the standalone window we built. No GPU control API.
param([switch]$Stream)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..\..\target")
$kit = Join-Path $root 'desktop224\kit'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$me = [Security.Principal.WindowsPrincipal]::new($identity)
if ($me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
    !$me.IsInRole([Security.Principal.SecurityIdentifier]::new('S-1-5-32-559'))) { throw 'Use an unelevated desktop with existing tracing rights' }
if (Get-Process -Name Trial,Reader224,Sol224Window,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Another trial is running' }
if (Get-Service Sol224Trial -ErrorAction SilentlyContinue) { throw 'Service already exists' }
$traces = logman.exe query -ets
if ($LASTEXITCODE -or ($traces | Select-String -SimpleMatch 'SpeedOfLight.Prototype224')) { throw 'Cannot confirm a clean start' }
$log = Join-Path $root ("desktop224\window-" + [Guid]::NewGuid().ToString('N') + ".log")
$window = Start-Process -FilePath "$root\Sol224Window.exe" -WindowStyle Normal -WorkingDirectory $root -PassThru -RedirectStandardOutput $log
try {
    $birth = $window.StartTime.ToUniversalTime().ToFileTimeUtc()
    Start-Sleep -Milliseconds 1200
    if ($window.HasExited) { throw 'The standalone window did not start' }
    $mode = if ($Stream) { 'display-stream' } else { 'display-reconnect' }
    & "$kit\Trial.exe" $mode $window.Id $birth
    $code = $LASTEXITCODE
    if ($code) { throw "Comparison failed ($code)" }
    if ($Stream -and !$window.HasExited) { throw 'Expected the test window to exit during capture' }
} finally {
    if (!$window.HasExited) { [void]$window.CloseMainWindow() }
    if (!$window.WaitForExit(102000)) { throw 'Standalone workload timeout' }
    Get-Content -LiteralPath $log
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ((Get-Process -Name Reader224,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) -and $timer.Elapsed.TotalSeconds -lt 17) { Start-Sleep -Milliseconds 250 }
    $traces = logman.exe query -ets
    if ($LASTEXITCODE -or ($traces | Select-String -SimpleMatch 'SpeedOfLight.Prototype224')) { throw 'Check outstanding prototype traces' }
    if (Get-Process -Name Trial,Reader224,Sol224Window,PresentMon-2.6.1-x64 -ErrorAction SilentlyContinue) { throw 'Outstanding trial process' }
    if (Get-Service Sol224Trial -ErrorAction SilentlyContinue) { throw 'Check service cleanup' }
    Write-Output 'No trial service, processes or traces remain'
    if ($window.ExitCode) { throw 'Window did not confirm display advances' }
}
