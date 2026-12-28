$ErrorActionPreference = 'Continue'
. 'D:\ssssswiztree\dist\rust-env.ps1'
Set-Location 'D:\ssssswiztree\tauri-ui\src-tauri'

function Invoke-Step([string]$name, [string]$logFile, [scriptblock]$body) {
  Write-Output "=== START $name ==="
  & $body *> $logFile
  $code = $LASTEXITCODE
  Write-Output "=== END $name EXIT=$code (log: $logFile) ==="
  if ($code -ne 0) {
    Get-Content $logFile -Tail 60
    exit $code
  }
}

Invoke-Step 'cargo test --lib' 'D:\ssssswiztree\tauri-ui\verify\cargo-test-lib.log' { cargo test --lib }
Invoke-Step 'cargo build (debug)' 'D:\ssssswiztree\tauri-ui\verify\cargo-build-debug.log' { cargo build }
Invoke-Step 'cargo build --release' 'D:\ssssswiztree\tauri-ui\verify\cargo-build-release.log' { cargo build --release }

foreach ($exe in @(
  'D:\ssssswiztree\tauri-ui\src-tauri\target\debug\dashao-huo-tauri.exe',
  'D:\ssssswiztree\tauri-ui\src-tauri\target\release\dashao-huo-tauri.exe'
)) {
  $bytes = [System.IO.File]::ReadAllBytes($exe)
  $txt = [System.Text.Encoding]::ASCII.GetString($bytes)
  $hasAdmin = $txt.Contains('level="requireAdministrator"')
  Write-Output "EXE: $exe (bytes=$($bytes.Length), mtime=$((Get-Item $exe).LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss')), embeds requireAdministrator=$hasAdmin)"
}
Write-Output "ALL_CARGO_STEPS_OK"
exit 0
