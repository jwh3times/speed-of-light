# Opt-in Windows desktop benchmark for #225. Build the isolated #224 kit first.
# Run one mode at a time. Keep the rendering load identical across modes.
param(
    [Parameter(Mandatory)][ValidateSet('off','idle','one','four')][string]$Mode,
    [switch]$Slow
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../target/validation225").Path
$kit = "$root\target\desktop224\kit"
$targets = @{off=0; idle=0; one=1; four=4}[$Mode]
$identity = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if ($identity.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
    !$identity.IsInRole([Security.Principal.SecurityIdentifier]::new('S-1-5-32-559'))) {
    throw 'Use a non-admin desktop with existing tracing rights'
}
$names = @('Trial','Reader224','PresentMon-2.6.1-x64')
function Assert-TrialAbsent {
    if (Get-Process -Name ($names + 'Sol224Game') -ErrorAction SilentlyContinue) { throw 'Trial process present' }
    if (Get-Service Sol224Trial -ErrorAction SilentlyContinue) { throw 'Trial service present' }
    foreach ($attempt in 1..3) {
        $list = logman.exe query -ets
        $code = $LASTEXITCODE
        if ($list -match 'SpeedOfLight\.Prototype224') { throw 'Trial trace present' }
        if ($code -eq 0) { return }
        # Same incomplete enumeration (0x80071068) as the #224 desktop check.
        if ($code -ne -2147020696 -or $attempt -eq 3) { throw "Trace query failed ($code)" }
        Start-Sleep -Milliseconds 500
    }
}
Assert-TrialAbsent
foreach ($image in 'Sol224Game.exe','Providers224.dll','Reader224.exe') {
    if ((Get-FileHash "$kit\$image").Hash -ne [IO.File]::ReadAllText("$kit\$image.sha256")) {
        throw "Changed kit file $image"
    }
}
$dir = Join-Path $root "$Mode-$([guid]::NewGuid())"
[void](New-Item -ItemType Directory $dir)
Write-Output $dir
function Start-TrialProcess($exe, $arguments, $log) {
    $info = [Diagnostics.ProcessStartInfo]::new($exe, $arguments)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.Environment.Remove('SOL225_LONG') | Out-Null
    $info.Environment['SOL225_LOG'] = "$dir\$log.log"
    $proc = [Diagnostics.Process]::Start($info)
    return @{proc=$proc; text=$proc.StandardOutput.ReadToEndAsync(); errors=$proc.StandardError.ReadToEndAsync(); log=$log}
}
function Complete-TrialProcess($job) {
    if (!$job.proc.WaitForExit(38000)) { throw "Timeout in $($job.log)" }
    $job.text.Result + $job.errors.Result | Set-Content "$dir\$($job.log).txt"
    if ($job.proc.ExitCode) { throw "Failed $($job.log), see $dir" }
}
$games = @()
$clients = @()
$fan = $null
$failures = @()
$seen = @{}
$peak = $pipelinePeak = $readers = $controllers = 0
try {
    foreach ($i in 0..3) {
        $games += Start-TrialProcess "$kit\Sol224Game.exe" "$i" "game$i"
    }
    Start-Sleep -Milliseconds 1200
    $fan = Start-TrialProcess "$PSScriptRoot\..\target\debug\examples\frame_deadlines.exe" '' 'fan'
    $clock = [Diagnostics.Stopwatch]::StartNew()
    if ($Mode -eq 'idle') { $clients += Start-TrialProcess "$kit\Trial.exe" 'idle' 'idle' }
    $schedule = if ($Slow) { 'fixed300' } else { 'fixed0' }
    for ($i=0; $i -lt $targets; $i++) {
        $game = $games[$i].proc
        $birth = $game.StartTime.ToUniversalTime().ToFileTimeUtc()
        $clients += Start-TrialProcess "$kit\Trial.exe" "display-stream $($game.Id) $birth $schedule during displayonly" "stream$i"
    }
    # Sample all capture processes together. Keep handles across reader replacement.
    while ($clock.Elapsed.TotalSeconds -lt 5.5) {
        $rss = $pipeline = $attached = $trial = 0
        foreach ($p in Get-Process -Name $names -ErrorAction SilentlyContinue) {
            if ($p.HasExited -or !$p.Path -or (Split-Path $p.Path) -ne $kit) { continue }
            $key = "$($p.Id)-$($p.StartTime.Ticks)"
            if (!$seen.ContainsKey($key)) {
                [void]$p.Handle
                $seen[$key] = $p
            }
            $rss += $p.WorkingSet64
            if ($p.ProcessName -ne 'PresentMon-2.6.1-x64') { $pipeline += $p.WorkingSet64 }
            if ($p.ProcessName -eq 'Reader224') { $attached++ }
            if ($p.ProcessName -eq 'Trial') { $trial++ }
        }
        $peak = [Math]::Max([long]$peak, [long]$rss)
        $pipelinePeak = [Math]::Max([long]$pipelinePeak, [long]$pipeline)
        $readers = [Math]::Max($readers, $attached)
        $controllers = [Math]::Max($controllers, [int][Math]::Floor($trial/3))
        Start-Sleep -Milliseconds 40
    }
    $cpuMs = $pipelineMs = 0
    foreach ($p in $seen.Values) {
        $ms = $p.TotalProcessorTime.TotalMilliseconds
        $cpuMs += $ms
        if ($p.ProcessName -ne 'PresentMon-2.6.1-x64') { $pipelineMs += $ms }
    }
    $seconds = $clock.Elapsed.TotalSeconds
    foreach ($job in $clients) {
        try { Complete-TrialProcess $job }
        catch { $failures += $_.Exception.Message }
    }
    if ($fan.proc.HasExited) { throw 'Fan monitor ended before the trial clients' }
    Complete-TrialProcess $fan
} finally {
    foreach ($job in $games) {
        try {
            if (!$job.proc.HasExited) { [void]$job.proc.CloseMainWindow() }
        } catch { $failures += $_.Exception.Message }
    }
    foreach ($job in $games) {
        try { Complete-TrialProcess $job }
        catch { $failures += $_.Exception.Message }
    }
    Assert-TrialAbsent
}
if ($failures) { throw ($failures -join [Environment]::NewLine) }
$ticks,$misses,$worst = $fan.text.Result.Trim().Split(' ')
@{
    targets=$targets; idle=($Mode -eq 'idle'); seconds=$seconds; logical=[Environment]::ProcessorCount
    cpuMs=$cpuMs; peakBytes=$peak; ticks=[int]$ticks; misses=[int]$misses; worstUs=[long]$worst
    readers=$readers; controllers=$controllers; schedule=$schedule; processes=$seen.Count
    pipelineMs=$pipelineMs; pipelinePeak=$pipelinePeak
} | ConvertTo-Json | Set-Content "$dir\trial.json"
$streams = @(Get-ChildItem "$dir\stream*.log")
if ($streams.Count -ne $targets) { throw 'Missing stream log' }
$logs = @($streams + @(Get-ChildItem "$dir\game*.txt") | ForEach-Object { $_.FullName })
node "$PSScriptRoot/validate-frames.mjs" "$dir\trial.json" @logs
if ($LASTEXITCODE) { throw 'Incomplete measurements' }
