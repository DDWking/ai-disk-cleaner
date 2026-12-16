#requires -Version 7.0
[CmdletBinding()]
param(
    [switch]$CI,
    [switch]$LiveAI,
    [switch]$Visual,
    [switch]$Open,
    [string]$Baseline,
    [string]$Review,
    [string]$Product,
    [ValidatePattern('^[a-zA-Z0-9_-]{1,48}$')][string]$Collect,
    [ValidatePattern('^[a-zA-Z]$')][string]$Drive,
    [string]$Trace
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = Split-Path -Parent $PSScriptRoot
$toolchain = Join-Path $root 'dist/rust-env.ps1'
if (Test-Path -LiteralPath $toolchain) { . $toolchain }
$opts = @()
if ($CI) { $opts += '--ci' }
if ($Visual) { $opts += '--visual' }
if ($LiveAI) { $opts += '--live-ai' }
if ($Open -and !$CI) { $opts += '--open' }
if ($Baseline) { $opts += @('--baseline', (Resolve-Path -LiteralPath $Baseline).Path) }
if ($Review) { $opts += @('--review', $Review) }
if ($Product) { $opts += @('--product', $Product) }
if ($Collect) { $opts += @('--collect', $Collect) }
if ($Drive) { $opts += @('--drive', $Drive) }
if ($Trace) { $opts += @('--trace', $Trace) }
$env:PYTHONUTF8 = '1'
& python -X utf8 (Join-Path $PSScriptRoot 'run.py') @opts
exit $LASTEXITCODE
