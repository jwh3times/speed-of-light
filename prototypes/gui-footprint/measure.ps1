# PROTOTYPE for #22 (GUI stack decision): throwaway. Measures one spike against the gates fixed
# before any number was seen:
#   hard gates (window closed, app in the tray, after -Settle seconds):
#     1. zero GPU engine utilisation across the spike's whole process tree, every sample;
#     2. at most 60 MiB of private bytes summed across that tree, every sample.
#   recorded only: cold start to first paint, memory and GPU with the window open.
# Read-only: it starts the spike, reads performance counters and process data, then stops it.
param(
    [Parameter(Mandatory)] [string] $Name,
    [Parameter(Mandatory)] [string] $Exe,
    [string] $Pipe = '\\.\pipe\sol-gui-spike',
    [int] $CloseAfter = 20,
    [int] $Settle = 300,
    [int] $Sample = 60,
    [string] $OutDir = (Join-Path $PSScriptRoot 'results')
)
$ErrorActionPreference = 'Stop'
$GateMiB = 60
New-Item -ItemType Directory -Force $OutDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$log = Join-Path $OutDir "$Name-$stamp-ready.log"

function Get-Tree([int] $root) {
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name
    $set = [System.Collections.Generic.HashSet[int]]::new()
    [void]$set.Add($root)
    do {
        $added = $false
        foreach ($p in $all) {
            if ($set.Contains([int]$p.ParentProcessId) -and -not $set.Contains([int]$p.ProcessId)) {
                [void]$set.Add([int]$p.ProcessId); $added = $true
            }
        }
    } while ($added)
    $all | Where-Object { $set.Contains([int]$_.ProcessId) } |
        ForEach-Object { [pscustomobject]@{ Pid = [int]$_.ProcessId; Name = $_.Name } }
}

function Get-Memory($tree) {
    $priv = 0L; $ws = 0L
    foreach ($t in $tree) {
        $p = Get-Process -Id $t.Pid -ErrorAction SilentlyContinue
        if ($p) { $priv += $p.PrivateMemorySize64; $ws += $p.WorkingSet64 }
    }
    [pscustomobject]@{ PrivateMiB = [math]::Round($priv / 1MB, 1); WorkingSetMiB = [math]::Round($ws / 1MB, 1) }
}

# Samples until $clock reaches $untilSec: GPU engine utilisation (each Get-Counter call is a
# one-second rate sample) and private bytes, summed over the tree.
function Measure-Window([int] $root, [double] $untilSec) {
    $rows = @()
    while ($clock.Elapsed.TotalSeconds -lt $untilSec) {
        $tree = Get-Tree $root
        $pids = $tree.Pid
        $gpu = 0.0; $dedicated = 0L
        $samples = (Get-Counter -Counter '\GPU Engine(*)\Utilization Percentage', '\GPU Process Memory(*)\Dedicated Usage' -ErrorAction SilentlyContinue).CounterSamples
        foreach ($s in $samples) {
            if ($s.InstanceName -match '^pid_(\d+)_' -and $pids -contains [int]$Matches[1]) {
                if ($s.Path -like '*utilization percentage') { $gpu += $s.CookedValue } else { $dedicated += [long]$s.CookedValue }
            }
        }
        $m = Get-Memory $tree
        $rows += [pscustomobject]@{
            Processes = $tree.Count; GpuPercent = [math]::Round($gpu, 4)
            GpuDedicatedMiB = [math]::Round($dedicated / 1MB, 1)
            PrivateMiB = $m.PrivateMiB; WorkingSetMiB = $m.WorkingSetMiB
        }
    }
    $rows
}

function Summarise($rows) {
    [pscustomobject]@{
        Samples = $rows.Count
        GpuPercentMax = ($rows.GpuPercent | Measure-Object -Maximum).Maximum
        GpuNonZeroSamples = @($rows | Where-Object GpuPercent -gt 0).Count
        GpuDedicatedMiBMax = ($rows.GpuDedicatedMiB | Measure-Object -Maximum).Maximum
        PrivateMiBMax = ($rows.PrivateMiB | Measure-Object -Maximum).Maximum
        PrivateMiBMean = [math]::Round(($rows.PrivateMiB | Measure-Object -Average).Average, 1)
        WorkingSetMiBMax = ($rows.WorkingSetMiB | Measure-Object -Maximum).Maximum
        ProcessesMax = ($rows.Processes | Measure-Object -Maximum).Maximum
    }
}

$t0 = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$proc = Start-Process -FilePath $Exe -ArgumentList @('--pipe', $Pipe, '--close-after', $CloseAfter, '--log', $log) -PassThru
try {
    # Window open: from 5 s after start until 3 s before the spike closes its own window.
    Start-Sleep -Seconds 5
    $open = Measure-Window $proc.Id ($CloseAfter - 3)
    $openTree = Get-Tree $proc.Id
    $ready = if (Test-Path $log) { (Get-Content $log | Select-Object -First 1) -replace '^ready ', '' } else { $null }
    $coldStartMs = if ($ready) { [long]$ready - $t0 } else { $null }

    # Window closed (the spike closes it at $CloseAfter): let it settle, then sample.
    $hiddenFrom = $CloseAfter + $Settle
    $wait = $hiddenFrom - $clock.Elapsed.TotalSeconds
    if ($wait -gt 0) { Start-Sleep -Milliseconds ([int]($wait * 1000)) }
    if ($proc.HasExited) { throw "$Name exited when its window closed; the tray must keep it alive" }
    $hidden = Measure-Window $proc.Id ($hiddenFrom + $Sample)
    $hiddenTree = Get-Tree $proc.Id
}
finally {
    foreach ($t in (Get-Tree $proc.Id | Sort-Object Pid -Descending)) {
        Stop-Process -Id $t.Pid -Force -ErrorAction SilentlyContinue
    }
}

$h = Summarise $hidden
$result = [pscustomobject]@{
    Name = $Name; Exe = $Exe; When = (Get-Date).ToString('o'); SettleSeconds = $Settle
    ColdStartMs = $coldStartMs
    Open = Summarise $open
    OpenProcesses = ($openTree | ForEach-Object { "$($_.Name)($($_.Pid))" }) -join ', '
    Hidden = $h
    HiddenProcesses = ($hiddenTree | ForEach-Object { "$($_.Name)($($_.Pid))" }) -join ', '
    GateZeroGpu = ($h.GpuNonZeroSamples -eq 0)
    GateMemory = ($h.PrivateMiBMax -le $GateMiB)
    HiddenSamples = $hidden
}
$result.PSObject.Properties.Remove('HiddenSamples') | Out-Null
$json = Join-Path $OutDir "$Name-$stamp.json"
[pscustomobject]@{ Summary = $result; HiddenSamples = $hidden; OpenSamples = $open } |
    ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8NoBOM $json
$result | Format-List
"Wrote $json"
