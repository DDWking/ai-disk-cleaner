$ErrorActionPreference = 'Continue'
. 'D:\ssssswiztree\dist\rust-env.ps1'
Set-Location 'D:\ssssswiztree\tauri-ui\src-tauri'
# 严格按验收口径：加载 dist/rust-env.ps1（其内设 CARGO_NET_OFFLINE=true）后直接 cargo build
# 预先已通过在线 cargo fetch 把 crates 下载到本机 cargo 缓存（未改动 dist/rust-env.ps1 文件）。
cargo build *> 'D:\ssssswiztree\tauri-ui\verify\cargo-build.log'
$code = $LASTEXITCODE
[System.IO.File]::WriteAllText('D:\ssssswiztree\tauri-ui\verify\cargo-build.exit', [string]$code)
Write-Output "CARGO_BUILD_EXIT=$code"
