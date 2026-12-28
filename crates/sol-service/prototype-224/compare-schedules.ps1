# Throwaway #224. Each run checks its own cleanup before the next window opens.
param([switch]$Reverse)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..\..\target\desktop224")
$logs = Join-Path $root ("schedules-" + [Guid]::NewGuid().ToString('N'))
[void](New-Item -ItemType Directory -Path $logs)
Write-Output "Logs $logs"
$order = @('ack0','fixed0','fixed200','ack200','ack300','fixed300')
if ($Reverse) { [array]::Reverse($order) }
foreach ($option in $order) {
    Write-Output "Starting $option"
    $log = Join-Path $logs "$option.log"
    # Read the transcript after the run so a live summary cannot stall the capture.
    pwsh -NoProfile -File "$PSScriptRoot\desktop-reconnect.ps1" -Schedule $option > $log
    $result = $LASTEXITCODE
    Get-Content -LiteralPath $log |
        Where-Object { $_ -match '^(Schedule |Stream read=|Peer rows=|No trial |initial=.*handle stop=)' }
    if ($result) { throw "Trial failed for $option ($result)" }
    if (@(Select-String -Path $log -Pattern "^Schedule $option ").Count -ne 2) {
        throw "Missing schedule observations for $option"
    }
}
