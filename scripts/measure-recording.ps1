# Run after cargo build --release --locked -p sol-cli. Keep measurements out of CI.
[CmdletBinding()]
param([ValidateRange(10, 3600)][int]$Seconds = 180)

$ErrorActionPreference = 'Stop'
$sol = (Resolve-Path "$PSScriptRoot/../target/release/sol.exe").Path
$directory = Join-Path (Split-Path $sol) ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $directory | Out-Null
$capture = Join-Path $directory 'capture.json'
$process = [System.Diagnostics.Process]::new()
$process.StartInfo.FileName = $sol
$process.StartInfo.WorkingDirectory = $directory
$process.StartInfo.UseShellExecute = $false
$process.StartInfo.Arguments = "record --simulate 1 --interval-ms 1000 --duration $Seconds --out capture.json"
try {
    if (!$process.Start()) { throw 'Failed to start sol' }
    # Retain a process handle for the final CPU counters.
    $null = $process.Handle
    $peak = 0
    $lastSize = 0
    $lastGrowth = 0
    $longest = 0
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (!$process.WaitForExit(100)) {
        $process.Refresh()
        if ($process.HasExited) { break }
        $peak = [Math]::Max([long]$peak, $process.PeakWorkingSet64)
        $partial = Get-Item -LiteralPath "$capture.partial" -ErrorAction SilentlyContinue
        if ($partial -and $partial.Length -gt $lastSize) {
            $now = $clock.Elapsed.TotalSeconds
            $longest = [Math]::Max([double]$longest, ($now - $lastGrowth))
            $lastGrowth = $now
            $lastSize = $partial.Length
        }
    }
    if ($process.ExitCode -ne 0) { throw "Capture failed in $directory" }
    $wall = ($process.ExitTime - $process.StartTime).TotalSeconds
    $cpu = $process.TotalProcessorTime.TotalSeconds
    $longest = [Math]::Max([double]$longest, ($wall - $lastGrowth))
    & $sol recording validate $capture
    if ($LASTEXITCODE -ne 0) { throw 'Invalid capture' }
    [pscustomobject]@{
        WallSeconds = $wall
        CpuSeconds = $cpu
        PercentOfOneCore = 100 * $cpu / $wall
        PeakWorkingSetMiB = $peak / 1MB
        LongestVisibleGapSeconds = $longest
        Output = $capture
    }
    if ($peak -le 0 -or $peak -ge 64MB -or 100 * $cpu -ge $wall -or $longest -gt 5) {
        throw 'Recording budget exceeded or counters missing'
    }
} finally {
    $process.Dispose()
}
