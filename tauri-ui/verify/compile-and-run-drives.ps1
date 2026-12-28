$ErrorActionPreference = 'Stop'
. 'D:\ssssswiztree\dist\rust-env.ps1'
$targetRoot = 'D:\ssssswiztree\tauri-ui\src-tauri\target'

$serdeRlib = (Get-ChildItem -Path $targetRoot -Recurse -Filter 'libserde-*.rlib' | Where-Object { $_.FullName -like '*build\serde\*\out\*' } | Select-Object -First 1).FullName
$winSysRlib = (Get-ChildItem -Path $targetRoot -Recurse -Filter 'libwindows_sys-*.rlib' | Where-Object { $_.FullName -like '*build\windows-sys\*\out\*' } | Select-Object -First 1).FullName
$serdeDeriveDll = (Get-ChildItem -Path $targetRoot -Recurse -Filter 'serde_derive-*.dll' | Select-Object -First 1).FullName
if (-not $serdeRlib -or -not $winSysRlib -or -not $serdeDeriveDll) { throw "missing artifacts" }

$depDirs = @(Get-ChildItem -Path $targetRoot -Recurse -Filter '*.rlib') + @(Get-ChildItem -Path $targetRoot -Recurse -Filter 'serde_derive-*.dll') | ForEach-Object { $_.DirectoryName } | Sort-Object -Unique
Write-Output "DEP_DIR_COUNT=$($depDirs.Count)"

$rsp = @(
    '--edition=2021',
    '-C', 'debuginfo=0',
    'D:\ssssswiztree\tauri-ui\verify\list_drives_harness.rs',
    '-o', 'D:\ssssswiztree\tauri-ui\verify\list_drives_harness.exe',
    '--extern', "serde=$serdeRlib",
    '--extern', "windows_sys=$winSysRlib"
)
foreach ($d in $depDirs) { $rsp += @('-L', "dependency=$d") }
$rspFile = 'D:\ssssswiztree\tauri-ui\verify\rustc-args.rsp'
# rustc @response-file 中路径含反斜杠安全写法：正斜杠避免转义歧义
$rsp = $rsp | ForEach-Object { $_ -replace '\\', '/' }
$rsp | Set-Content -Encoding ascii $rspFile

$outLog = 'D:\ssssswiztree\tauri-ui\verify\drives-harness-build.log'
$errLog = 'D:\ssssswiztree\tauri-ui\verify\drives-harness-build.err.log'
$rustcExe = (Get-Command rustc).Source
$p = Start-Process -FilePath $rustcExe -ArgumentList "@$rspFile" -Wait -PassThru -NoNewWindow -RedirectStandardOutput $outLog -RedirectStandardError $errLog
$buildCode = $p.ExitCode
Write-Output "HARNESS_RUSTC_EXIT=$buildCode"
if ($buildCode -ne 0) {
    Get-Content $errLog -Tail 40
    Get-Content $outLog -Tail 10
    exit $buildCode
}

$runOut = 'D:\ssssswiztree\tauri-ui\verify\drives-real.json'
$runErr = 'D:\ssssswiztree\tauri-ui\verify\drives-real.err.log'
$rp = Start-Process -FilePath 'D:\ssssswiztree\tauri-ui\verify\list_drives_harness.exe' -Wait -PassThru -NoNewWindow -RedirectStandardOutput $runOut -RedirectStandardError $runErr
Write-Output "HARNESS_RUN_EXIT=$($rp.ExitCode)"
Get-Content $runOut
