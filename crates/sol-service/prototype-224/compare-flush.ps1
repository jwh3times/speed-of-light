# Disposable #224. Keep the dispatch schedule unchanged within each comparison.
param([switch]$Reverse,[switch]$AfterAck)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..\..\target\desktop224")
$logs = Join-Path $root ("flush-" + [Guid]::NewGuid().ToString('N'))
[void](New-Item -ItemType Directory -Path $logs)
Write-Output "Logs $logs"
$prefix = if ($AfterAck) { 'ack' } else { 'fixed' }
$order = @('200-wait','200-during','300-during','300-wait','0-wait','0-during')
if ($Reverse) { [array]::Reverse($order) }
$overflows = 0
foreach ($case in $order) {
    $delay,$mode = $case.Split('-')
    $schedule = "$prefix$delay"
    $log = Join-Path $logs "$schedule-$mode.log"
    Write-Output "Starting $schedule $mode"
    pwsh -NoProfile -File "$PSScriptRoot\desktop-reconnect.ps1" -Schedule $schedule -FlushMode $mode > $log
    $result = $LASTEXITCODE
    $lines = Get-Content -LiteralPath $log
    $lines | Where-Object { $_ -match '^(FlushClock|Queue full|Poll maxima|Schedule |No trial |initial=.*handle stop=)' }
    if ($lines -notcontains 'No trial service, processes or traces remain') { throw 'Cleanup unconfirmed' }
    if ($result -and ($lines -match '^Queue full at ')) {
        $overflows++
        Write-Warning "Queue overflow in $schedule $mode. Preserve the failed run."
        continue
    }
    if ($result -or @($lines -match "^FlushClock $mode $schedule ").Count -ne 2) {
        throw "Incomplete trial for $schedule $mode ($result)"
    }
}
if ($overflows) { throw "$overflows trials reached the queue limit. See $logs" }
