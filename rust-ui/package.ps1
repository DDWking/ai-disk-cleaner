[CmdletBinding()]
param([switch]$Motion, [switch]$Scan, [switch]$Organize, [switch]$Review, [switch]$Clean, [switch]$Startup, [switch]$AI, [switch]$Shell, [switch]$Workspace, [switch]$Continuity, [switch]$Purpose, [switch]$Policy, [switch]$Language, [switch]$Stability, [switch]$Parity, [switch]$A11y, [switch]$UIFix, [switch]$P0P1, [switch]$ProjectBuilds, [switch]$CacheReview)
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
$priorFxc = $env:GPUI_FXC_PATH
try {
    if (!$priorFxc) {
        $fxc = Get-Command fxc.exe -ErrorAction SilentlyContinue
        if ($fxc) { $env:GPUI_FXC_PATH = $fxc.Source }
    }
    $target = 'x86_64-pc-windows-msvc'
    $folder = if ($Organize) { 'DashaoHuo-GPUI-Organize-win-x64' } elseif ($Scan) { 'DashaoHuo-GPUI-Scan-win-x64' } elseif ($Motion) { 'DashaoHuo-GPUI-Motion-win-x64' } else { 'DashaoHuo-GPUI-win-x64' }
    if ($Review) { $folder = 'DashaoHuo-GPUI-Review-win-x64' }
    if ($Clean) { $folder = 'DashaoHuo-GPUI-Clean-win-x64' }
    if ($Startup) { $folder = 'DashaoHuo-GPUI-Startup-win-x64' }
    if ($AI) { $folder = 'DashaoHuo-GPUI-AI-win-x64' }
    if ($Shell) { $folder = 'DashaoHuo-GPUI-Shell-win-x64' }
    if ($Workspace) { $folder = 'DashaoHuo-GPUI-Workspace-win-x64' }
    if ($Continuity) { $folder = 'DashaoHuo-GPUI-Continuity-win-x64' }
    if ($Purpose) { $folder = 'DashaoHuo-GPUI-Purpose-win-x64' }
    if ($Policy) { $folder = 'DashaoHuo-GPUI-Policy-win-x64' }
    if ($Language) { $folder = 'DashaoHuo-GPUI-Language-win-x64' }
    if ($Stability) { $folder = 'DashaoHuo-GPUI-Stability-win-x64' }
    if ($Parity) { $folder = 'DashaoHuo-GPUI-Parity-win-x64' }
    if ($A11y) { $folder = 'DashaoHuo-GPUI-A11y-win-x64' }
    if ($UIFix) { $folder = 'DashaoHuo-GPUI-UIFix-win-x64' }
    if ($P0P1) { $folder = 'DashaoHuo-GPUI-P0P1-win-x64' }
    if ($ProjectBuilds) { $folder = 'DashaoHuo-GPUI-ProjectBuilds-win-x64' }
    if ($CacheReview) { $folder = 'DashaoHuo-GPUI-CacheReview-win-x64' }
    $dest = Join-Path $PSScriptRoot "../dist/$folder"
    cargo fmt --check
    if ($LASTEXITCODE) { throw 'Rust formatting failed' }
    cargo test --locked --release --target $target
    if ($LASTEXITCODE) { throw 'Rust tests failed' }
    cargo build --release --target $target --locked
    if ($LASTEXITCODE) { throw 'Rust build failed' }
    $meta = cargo metadata --format-version 1 --locked --no-deps | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $binary = Join-Path $meta.target_directory "$target/release/dashao-huo.exe"
    New-Item -ItemType Directory -Force -Path $dest | Out-Null
    Copy-Item -LiteralPath $binary -Destination (Join-Path $dest 'DashaoHuo.exe')
    Copy-Item -LiteralPath 'README.md','MIGRATION.md','../LICENSE','../src/AiDiskCleaner/Assets/Lucide-LICENSE.txt' -Destination $dest
    Get-Item (Join-Path $dest 'DashaoHuo.exe') | Select-Object FullName,Length
} finally {
    $env:GPUI_FXC_PATH = $priorFxc
    Pop-Location
}
