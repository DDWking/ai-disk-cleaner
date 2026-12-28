$ErrorActionPreference = 'Stop'
. 'D:\ssssswiztree\dist\rust-env.ps1'
Push-Location 'D:\ssssswiztree\tauri-ui\src-tauri'
try {
    cargo build --release --quiet
    $exitCode = $LASTEXITCODE
} finally {
    Pop-Location
}
exit $exitCode
