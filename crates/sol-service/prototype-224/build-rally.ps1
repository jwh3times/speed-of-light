# Standalone game fixture only. Build in the disposable desktop kit.
$ErrorActionPreference = 'Stop'
$kit = [IO.Path]::GetFullPath("$PSScriptRoot\..\..\..\target\desktop224\kit")
$vs = & "C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Visual C++ required' }
Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
cl.exe /nologo /std:c++17 /EHsc /MT /DSTANDALONE /DRALLY /DNOMINMAX "$PSScriptRoot\Hardware.cpp" "/Fo$kit\..\rally.obj" d3d11.lib user32.lib /link "/OUT:$kit\Sol224Game.exe"
if ($LASTEXITCODE) { throw 'Direct3D game build failed' }
$hash = (Get-FileHash "$kit\Sol224Game.exe").Hash
Set-Content -LiteralPath "$kit\Sol224Game.exe.sha256" -Value $hash -Encoding ascii -NoNewline
Write-Output "Built Sol224Game.exe $hash"
