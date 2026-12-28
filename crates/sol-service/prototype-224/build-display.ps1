# Build only. Does not install or start anything.
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$root = [IO.Path]::GetFullPath("$PSScriptRoot\..\..\..\target")
$out = Join-Path $root 'guest224'
$file = Join-Path $root 'PresentMon-2.6.1-x64.exe'
if ((Get-FileHash $file).Hash -ne '809C339627136CB618B1C702A330045614D90BED42A9A4C74F0D817D8142845A') {
    throw 'Wrong console digest'
}
dotnet publish Trial.csproj -c Release -r win-x64 --self-contained true --nologo -o $out --source https://api.nuget.org/v3/index.json
if ($LASTEXITCODE) { throw 'Build failed' }
$vs = & "C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Visual C++ required' }
Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
cl.exe /nologo /EHsc /MT /LD Hardware.cpp "/Fo$root\display224.obj" d3d11.lib user32.lib /link "/IMPLIB:$root\display224.lib" "/OUT:$out\Display224.dll"
if ($LASTEXITCODE) { throw 'Hardware workload build failed' }
cl.exe /nologo /EHsc /MT /DSTANDALONE Hardware.cpp "/Fo$root\window224.obj" d3d11.lib user32.lib /link "/OUT:$root\Sol224Window.exe"
if ($LASTEXITCODE) { throw 'Standalone workload build failed' }
cl.exe /nologo /EHsc /MT /LD Group.cpp "/Fo$root\group224.obj" /link "/IMPLIB:$root\group224.lib" "/OUT:$out\Group224.dll"
if ($LASTEXITCODE) { throw 'Collector process group build failed' }
Copy-Item -LiteralPath "$PSScriptRoot\run-guest.ps1" -Destination $out
Write-Output "Built $out"
