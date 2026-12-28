[CmdletBinding()]
param([switch]$Motion, [switch]$Scan, [switch]$Organize, [switch]$Review, [switch]$Clean, [switch]$Startup, [switch]$AI, [switch]$Shell, [switch]$Workspace, [switch]$Continuity, [switch]$Purpose, [switch]$Policy, [switch]$Language, [switch]$Stability, [switch]$Parity, [switch]$A11y, [switch]$UIFix, [switch]$P0P1, [switch]$ProjectBuilds, [switch]$CacheReview, [switch]$DataGuard, [switch]$FolderView, [switch]$FolderPreload, [switch]$ScanFirst, [switch]$ScanProgress, [switch]$AIAnalysis, [switch]$AIAnalysisReady, [switch]$AIClarity, [switch]$ProductV2, [switch]$ProductV2Fix, [switch]$Agent, [switch]$AgentVisual)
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
    if ($DataGuard) { $folder = 'DashaoHuo-GPUI-DataGuard-win-x64' }
    if ($FolderView) { $folder = 'DashaoHuo-GPUI-FolderView-win-x64' }
    if ($FolderPreload) { $folder = 'DashaoHuo-GPUI-FolderPreload-win-x64' }
    if ($ScanFirst) { $folder = 'DashaoHuo-GPUI-ScanFirst-win-x64' }
    if ($ScanProgress) { $folder = 'DashaoHuo-GPUI-ScanProgress-win-x64' }
    if ($AIAnalysis) { $folder = 'DashaoHuo-GPUI-AIAnalysis-win-x64' }
    if ($AIAnalysisReady) { $folder = 'DashaoHuo-GPUI-AIAnalysisReady-win-x64' }
    if ($AIClarity) { $folder = 'DashaoHuo-GPUI-AIClarity-win-x64' }
    if ($ProductV2) { $folder = 'DashaoHuo-GPUI-ProductV2-win-x64' }
    if ($ProductV2Fix) { $folder = 'DashaoHuo-GPUI-ProductV2Fix-win-x64' }
    if ($Agent) { $folder = 'DashaoHuo-GPUI-Agent-win-x64' }
    if ($AgentVisual) { $folder = 'DashaoHuo-GPUI-AgentVisual-win-x64' }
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
    if ($Agent -or $AgentVisual) {
        Copy-Item -LiteralPath 'README-Agent.md' -Destination (Join-Path $dest 'README.md')
        Copy-Item -LiteralPath 'MIGRATION-Agent.md' -Destination (Join-Path $dest 'MIGRATION.md')
        Copy-Item -LiteralPath '../LICENSE','../src/AiDiskCleaner/Assets/Lucide-LICENSE.txt' -Destination $dest
    } elseif ($ProductV2 -or $ProductV2Fix) {
        Copy-Item -LiteralPath 'README-ProductV2.md' -Destination (Join-Path $dest 'README.md')
        Copy-Item -LiteralPath 'MIGRATION-ProductV2.md' -Destination (Join-Path $dest 'MIGRATION.md')
        Copy-Item -LiteralPath '../LICENSE' -Destination $dest
        Copy-Item -LiteralPath '../src/AiDiskCleaner/Assets/Lucide-LICENSE.txt' -Destination $dest
    } else {
        Copy-Item -LiteralPath 'README.md','MIGRATION.md','../LICENSE','../src/AiDiskCleaner/Assets/Lucide-LICENSE.txt' -Destination $dest
    }
    Get-Item (Join-Path $dest 'DashaoHuo.exe') | Select-Object FullName,Length
} finally {
    $env:GPUI_FXC_PATH = $priorFxc
    Pop-Location
}
