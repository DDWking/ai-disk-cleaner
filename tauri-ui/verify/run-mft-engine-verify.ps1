param(
    [ValidateSet('debug', 'release')]
    [string]$Profile = 'debug',
    [Parameter(Mandatory = $true)]
    [string]$ConfigDir,
    [Parameter(Mandatory = $true)]
    [string]$LogPath,
    [Parameter(Mandatory = $true)]
    [string]$ErrorLogPath
)

$ErrorActionPreference = 'Stop'
$tempRoot = (Resolve-Path -LiteralPath $env:TEMP).Path.TrimEnd('\') + '\'
$resolvedConfig = [System.IO.Path]::GetFullPath($ConfigDir)
if (-not $resolvedConfig.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Benchmark config must be isolated under TEMP.'
}
New-Item -ItemType Directory -Path $resolvedConfig -Force | Out-Null

$verifyDir = $PSScriptRoot
$env:DASHAOHUO_CONFIG_DIR = $resolvedConfig
$env:TAURI_VERIFY_PROFILE = $Profile
Push-Location $verifyDir
try {
    $node = Start-Process -FilePath (Get-Command node).Source `
        -ArgumentList @('verify-mft-engine.mjs') `
        -WorkingDirectory $verifyDir `
        -WindowStyle Hidden `
        -RedirectStandardOutput $LogPath `
        -RedirectStandardError $ErrorLogPath `
        -PassThru `
        -Wait
    $exitCode = $node.ExitCode
} finally {
    Pop-Location
    Remove-Item Env:DASHAOHUO_CONFIG_DIR -ErrorAction SilentlyContinue
    Remove-Item Env:TAURI_VERIFY_PROFILE -ErrorAction SilentlyContinue
}

if ($exitCode -eq 0) {
    $resolved = (Resolve-Path -LiteralPath $resolvedConfig).Path
    if ($resolved.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase)) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    } else {
        throw 'Refusing to clean benchmark config outside TEMP.'
    }
}
exit $exitCode
