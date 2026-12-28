# Throwaway #224 local build only. Operates on three disposable source checkouts.
$ErrorActionPreference = 'Stop'
$buildRoot = [IO.Path]::GetFullPath("$PSScriptRoot\..\..\..\target\desktop224")
$out = Join-Path $buildRoot 'kit'
New-Item -ItemType Directory -Force -Path $out | Out-Null
Set-Location -LiteralPath $out
$vs = & "C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Visual C++ required' }
Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
if ((git -C "$buildRoot\cereal224" rev-parse HEAD) -ne 'ebef1e929807629befafbb2918ea1a08c7194554' -or
    (git -C "$buildRoot\headers224\concurrentqueue\moodycamel" rev-parse HEAD) -ne '6dd38b8a1dbaa7863aa907045f32308a56a6ff5d') {
    throw 'Use the pinned headers'
}
$upstream = Join-Path $buildRoot 'upstream224'
$revision = git -C $upstream rev-parse HEAD
if ($LASTEXITCODE -or $revision -ne '95d0312ab564d89f4b98278a3501ba347259f6cb') { throw 'Check PresentMon source revision' }
git -C $upstream apply --reverse --check --unidiff-zero "$PSScriptRoot\reader.patch" 2>$null
if ($LASTEXITCODE) { git -C $upstream apply --unidiff-zero "$PSScriptRoot\reader.patch" }
if ($LASTEXITCODE) { throw 'Cannot separate reader from controller' }
git -C $upstream apply --reverse --check --unidiff-zero "$PSScriptRoot\row-clock.patch" 2>$null
if ($LASTEXITCODE) { git -C $upstream apply --unidiff-zero "$PSScriptRoot\row-clock.patch" }
if ($LASTEXITCODE) { throw 'Cannot instrument the v2 CSV writer' }
git -C $upstream apply --reverse --check --unidiff-zero "$PSScriptRoot\loop-clock.patch" 2>$null
if ($LASTEXITCODE) { git -C $upstream apply --unidiff-zero "$PSScriptRoot\loop-clock.patch" }
if ($LASTEXITCODE) { throw 'Cannot instrument the output loop' }
$build = Join-Path $upstream 'build224'
# Skip the CLI framework, unrelated pipe transports and vendor reflection.
$common = Join-Path $upstream 'IntelPresentMon\CommonUtilities\CommonUtilities.vcxproj'
[xml]$project = Get-Content -LiteralPath $common -Raw
foreach ($unit in @($project.Project.ItemGroup.ClCompile)) {
    if ($unit.Include -match '^(cli\\|pipe\\|ref\\|log\\NamedPipe)') {
        [void]$unit.ParentNode.RemoveChild($unit)
    }
}
$includes = "$buildRoot\cereal224\include;$buildRoot\headers224;$upstream"
foreach ($group in $project.Project.ItemDefinitionGroup) {
    if ($group.ClCompile.AdditionalIncludeDirectories) {
        $group.ClCompile.AdditionalIncludeDirectories = $includes + ';' + $group.ClCompile.AdditionalIncludeDirectories
    }
}
$project.Save($common)
$env:INCLUDE = "$includes;$env:INCLUDE"
# MSBuild reconstructs INCLUDE for each project. Supply paths directly to cl as well.
# Cereal 1.3.2 bundles RapidJSON enum operations deprecated by C++20 (C5054).
$env:CL = "/I$buildRoot\cereal224\include /I$buildRoot\headers224 /I$upstream /MP4 /wd5054"
msbuild.exe "$upstream\PresentMon\ConsoleApplication.sln" /nologo /m:2 /v:minimal /p:Configuration=Release /p:Platform=x64 /p:PlatformToolset=v145 "/p:OutDir=$build\"
if ($LASTEXITCODE) { throw 'Console reader build failed' }
$reader = @(Get-ChildItem -LiteralPath $build -File -Filter 'PresentMon*.exe')
if ($reader.Count -ne 1) { throw 'Expected one reader' }
Copy-Item -LiteralPath $reader[0].FullName -Destination "$out\Reader224.exe"
$libs = @(Get-ChildItem -LiteralPath $build -File -Filter '*.lib' | Where-Object { $_.Name -match '^(PresentData|IPMCommonUtilities).*\.lib$' })
if ($libs.Count -ne 2) { Get-ChildItem $build -Name; throw 'Expected provider and common libraries' }
cl.exe /nologo /std:c++latest /EHsc /MT /LD /DNDEBUG /DWIN32_LEAN_AND_MEAN "/I$upstream\PresentData" "/I$upstream" "/I$upstream\IntelPresentMon" "$PSScriptRoot\Providers.cpp" "$upstream\PresentMon\LogSetup.cpp" $libs.FullName advapi32.lib shell32.lib tdh.lib user32.lib /link /LTCG "/OUT:$out\Providers224.dll"
if ($LASTEXITCODE) { throw 'Provider configuration build failed' }
foreach ($file in 'Reader224.exe','Providers224.dll') {
    $hash = (Get-FileHash "$out\$file").Hash
    Set-Content -LiteralPath "$out\$file.sha256" -Value $hash -Encoding ascii -NoNewline
    Write-Output "Built $file $hash"
}
