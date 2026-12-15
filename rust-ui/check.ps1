#requires -Version 7.0
<#
.SYNOPSIS
    Verifies the Rust/GPUI app in rust-ui/ (toolchain, fmt, clippy, tests, build, optional package).

.DESCRIPTION
    Verification gate used by .github/workflows/rust-build.yml, .github/workflows/gpui-release.yml
    and rust-ui/release.ps1. Steps run in order and the script stops at the first failure:

      toolchain  rustc in rust-ui/ must match the channel pinned in rust-toolchain.toml
      fmt        cargo fmt --check
      clippy     cargo clippy --locked --release --target x86_64-pc-windows-msvc --all-targets -- -D warnings
      test       cargo test --locked --release --target x86_64-pc-windows-msvc
      build      cargo build --locked --release --target x86_64-pc-windows-msvc
      package    ./package.ps1 (only with -Package) -> dist\DashaoHuo-GPUI-win-x64

    Exits 0 only when every enabled step passed. On the first failure it prints
    "CHECK FAIL <step>: <message>" and exits 1. A transcript is written to
    dist\verify\logs\check-<yyyyMMdd-HHmmss>.log (gitignored scratch; override with -LogDir).

    Local offline builds: when dist\rust-env.ps1 exists (machine-specific, gitignored) it is
    dot-sourced before the steps so PATH/LIB/INCLUDE/GPUI_FXC_PATH/CARGO_NET_OFFLINE match the
    local toolchain. CI does not have that file. If GPUI_FXC_PATH is not set, the script also
    looks for the Windows SDK fxc.exe (its directory also holds rc.exe, which build.rs needs
    through winres).

    This script is NOT run by the WPF build or scripts/release.ps1 (the WPF release path is
    intentionally unchanged).

.PARAMETER SkipFmt
    Skip 'cargo fmt --check'.

.PARAMETER SkipClippy
    Skip clippy.

.PARAMETER SkipTests
    Skip 'cargo test'.

.PARAMETER SkipBuild
    Skip 'cargo build'.

.PARAMETER Package
    Also run rust-ui/package.ps1 after the build (produces dist\DashaoHuo-GPUI-win-x64).

.PARAMETER LogDir
    Directory for the transcript. Default: dist\verify\logs under the repo root.

.EXAMPLE
    pwsh -NoProfile -ExecutionPolicy Bypass -File rust-ui/check.ps1

.EXAMPLE
    pwsh -NoProfile -ExecutionPolicy Bypass -File rust-ui/check.ps1 -SkipFmt -SkipClippy -SkipTests

.NOTES
    Requires PowerShell 7+. For the local offline environment either dot-source
    dist\rust-env.ps1 first or let this script load it automatically.
#>
[CmdletBinding()]
param(
    [switch]$SkipFmt,
    [switch]$SkipClippy,
    [switch]$SkipTests,
    [switch]$SkipBuild,
    [switch]$Package,
    [string]$LogDir
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
# Native tools report failure through $LASTEXITCODE; keep stderr from becoming terminating errors.
$PSNativeCommandUseErrorActionPreference = $false

$rustUi = $PSScriptRoot
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$target = 'x86_64-pc-windows-msvc'
$localEnv = Join-Path $repoRoot 'dist\rust-env.ps1'
$priorFxc = $env:GPUI_FXC_PATH

function Resolve-FxcPath {
    if (![string]::IsNullOrWhiteSpace($env:GPUI_FXC_PATH)) {
        if (Test-Path -LiteralPath $env:GPUI_FXC_PATH -PathType Leaf) { return $env:GPUI_FXC_PATH }
    }
    $cmd = Get-Command fxc.exe -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { return $cmd.Source }

    $bins = [Collections.Generic.List[string]]::new()
    $sdkDir = $env:WindowsSdkDir
    if (![string]::IsNullOrWhiteSpace($sdkDir)) { $bins.Add((Join-Path $sdkDir 'bin')) }
    $programFilesX86 = [Environment]::GetFolderPath('ProgramFilesX86')
    if (![string]::IsNullOrWhiteSpace($programFilesX86)) {
        $bins.Add((Join-Path $programFilesX86 'Windows Kits\10\bin'))
    }
    $found = [Collections.Generic.List[string]]::new()
    foreach ($bin in $bins) {
        if (!(Test-Path -LiteralPath $bin -PathType Container)) { continue }
        $versions = @(Get-ChildItem -LiteralPath $bin -Directory -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } |
            Sort-Object { [version]$_.Name } -Descending)
        foreach ($ver in $versions) {
            $candidate = Join-Path $ver.FullName 'x64\fxc.exe'
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { $found.Add($candidate) }
        }
    }
    $withRc = @($found | Where-Object { Test-Path -LiteralPath (Join-Path (Split-Path -Parent $_) 'rc.exe') -PathType Leaf })
    if ($withRc.Count -gt 0) { return $withRc[0] }
    if ($found.Count -gt 0) { return $found[0] }
    return $null
}

function Get-RustcVersionText {
    try {
        $out = & rustc --version 2>$null
        if ($LASTEXITCODE -ne 0 -or $null -eq $out) { return $null }
        return (($out | Out-String).Trim())
    } catch {
        return $null
    }
}

function Invoke-CargoStep {
    param(
        [Parameter(Mandatory)][string]$Step,
        [Parameter(Mandatory)][string]$Label,
        [Parameter(Mandatory)][string[]]$CargoArgs
    )
    Write-Host ""
    Write-Host ("==> [{0}] {1}" -f $Step, $Label) -ForegroundColor Cyan
    $stepClock = [Diagnostics.Stopwatch]::StartNew()
    & cargo @CargoArgs
    $code = $LASTEXITCODE
    $stepClock.Stop()
    if ($code -ne 0) {
        throw ("cargo exited with code {0} after {1:N1}s (see transcript: {2})" -f $code, $stepClock.Elapsed.TotalSeconds, $logPath)
    }
    Write-Host ("<== [{0}] ok ({1:N1}s)" -f $Step, $stepClock.Elapsed.TotalSeconds)
}

$logRoot = if ([string]::IsNullOrWhiteSpace($LogDir)) { Join-Path $repoRoot 'dist\verify\logs' } else { [IO.Path]::GetFullPath($LogDir, $repoRoot) }
[IO.Directory]::CreateDirectory($logRoot) | Out-Null
$logPath = Join-Path $logRoot ("check-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + ".log")

$clock = [Diagnostics.Stopwatch]::StartNew()
$exitCode = 1
$failedStep = 'setup'
$passed = [Collections.Generic.List[string]]::new()
$transcript = $false

Push-Location -LiteralPath $rustUi
try {
    try {
        Start-Transcript -LiteralPath $logPath -Force | Out-Null
        $transcript = $true
    } catch {
        Write-Warning "Transcript disabled: $($_.Exception.Message)"
    }

    Write-Host "== rust-ui/check.ps1 =="
    Write-Host "repo:    $repoRoot"
    Write-Host "target:  $target"
    Write-Host "log:     $logPath"

    # Local offline environment (machine-specific, gitignored; CI does not have this file).
    if (Test-Path -LiteralPath $localEnv -PathType Leaf) {
        Write-Host "loading local environment: $localEnv (gitignored)"
        . $localEnv
    }

    $fxc = Resolve-FxcPath
    if ($fxc) {
        if ([string]::IsNullOrWhiteSpace($env:GPUI_FXC_PATH)) { $env:GPUI_FXC_PATH = $fxc }
        Write-Host "fxc:     $fxc"
    } else {
        Write-Warning 'fxc.exe not found and GPUI_FXC_PATH is not set; build.rs will rely on rc.exe from PATH (Windows SDK required).'
    }

    # 1. Toolchain: rustc must be the pinned channel, not the global default.
    $failedStep = 'toolchain'
    Write-Host ""
    Write-Host "==> [toolchain] rustc in rust-ui/ must match rust-toolchain.toml" -ForegroundColor Cyan
    $toolchainFile = Join-Path $rustUi 'rust-toolchain.toml'
    if (!(Test-Path -LiteralPath $toolchainFile -PathType Leaf)) { throw "Missing rust-toolchain.toml in $rustUi." }
    $toolchainText = Get-Content -LiteralPath $toolchainFile -Raw
    if ($toolchainText -notmatch '(?m)^\s*channel\s*=\s*"([^"]+)"') { throw 'rust-toolchain.toml has no channel = "..." entry.' }
    $requiredChannel = $Matches[1]
    $rustcText = Get-RustcVersionText
    $requiredPrefix = "rustc $requiredChannel"
    $toolchainOk = $false
    if ($rustcText) {
        $toolchainOk = ($rustcText -eq $requiredPrefix) -or $rustcText.StartsWith("$requiredPrefix ")
    }
    if (!$toolchainOk) {
        $shown = if ($rustcText) { $rustcText } else { '(rustc not found)' }
        throw ("Rust toolchain mismatch: rust-ui/rust-toolchain.toml pins '{0}', but 'rustc --version' in rust-ui/ reported '{1}'. Install the pinned toolchain with 'rustup toolchain install {0} --profile minimal --component rustfmt --component clippy' (or run 'rustup show' inside rust-ui/). For the local offline environment, dot-source dist/rust-env.ps1 first. Note: a global rustc outside rust-ui/ may be a different version; this check runs inside rust-ui/ on purpose." -f $requiredChannel, $shown)
    }
    Write-Host "<== [toolchain] ok: $rustcText"
    $passed.Add('toolchain')

    # 2. Format.
    $failedStep = 'fmt'
    if ($SkipFmt) {
        Write-Host ""
        Write-Host "==> [fmt] skipped (-SkipFmt)" -ForegroundColor DarkGray
    } else {
        Invoke-CargoStep -Step 'fmt' -Label 'cargo fmt --check' -CargoArgs @('fmt', '--check')
        $passed.Add('fmt')
    }

    # 3. Clippy (warnings are errors).
    $failedStep = 'clippy'
    if ($SkipClippy) {
        Write-Host ""
        Write-Host "==> [clippy] skipped (-SkipClippy)" -ForegroundColor DarkGray
    } else {
        Invoke-CargoStep -Step 'clippy' -Label "cargo clippy --locked --release --target $target --all-targets -- -D warnings" -CargoArgs @('clippy', '--locked', '--release', '--target', $target, '--all-targets', '--', '-D', 'warnings')
        $passed.Add('clippy')
    }

    # 4. Tests.
    $failedStep = 'test'
    if ($SkipTests) {
        Write-Host ""
        Write-Host "==> [test] skipped (-SkipTests)" -ForegroundColor DarkGray
    } else {
        Invoke-CargoStep -Step 'test' -Label "cargo test --locked --release --target $target" -CargoArgs @('test', '--locked', '--release', '--target', $target)
        $passed.Add('test')
    }

    # 5. Build.
    $failedStep = 'build'
    if ($SkipBuild) {
        Write-Host ""
        Write-Host "==> [build] skipped (-SkipBuild)" -ForegroundColor DarkGray
    } else {
        Invoke-CargoStep -Step 'build' -Label "cargo build --locked --release --target $target" -CargoArgs @('build', '--locked', '--release', '--target', $target)
        $passed.Add('build')
    }

    # 6. Optional packaging (package.ps1 keeps its own fmt/test/build; -Skip* flags do not skip them).
    if ($Package) {
        $failedStep = 'package'
        Write-Host ""
        Write-Host "==> [package] rust-ui/package.ps1 -> dist\DashaoHuo-GPUI-win-x64" -ForegroundColor Cyan
        $pkgClock = [Diagnostics.Stopwatch]::StartNew()
        & (Join-Path $rustUi 'package.ps1')
        $pkgCode = $LASTEXITCODE
        $pkgClock.Stop()
        if ($pkgCode -ne 0) { throw "package.ps1 exited with code $pkgCode after $('{0:N1}' -f $pkgClock.Elapsed.TotalSeconds)s (see transcript: $logPath)" }
        Write-Host ("<== [package] ok ({0:N1}s)" -f $pkgClock.Elapsed.TotalSeconds)
        $passed.Add('package')
    }

    $failedStep = ''
    $clock.Stop()
    Write-Host ""
    Write-Host ("CHECK PASS - {0} step(s): {1} ({2:N1}s)" -f $passed.Count, ($passed -join ', '), $clock.Elapsed.TotalSeconds) -ForegroundColor Green
    $exitCode = 0
} catch {
    $clock.Stop()
    $message = ($_.Exception.Message -replace '\r?\n', ' | ')
    Write-Host ""
    Write-Host ("CHECK FAIL {0}: {1}" -f $failedStep, $message) -ForegroundColor Red
    Write-Host ("elapsed: {0:N1}s | log: {1}" -f $clock.Elapsed.TotalSeconds, $logPath)
    $exitCode = 1
} finally {
    if ($transcript) {
        try { Stop-Transcript | Out-Null } catch { }
    }
    $env:GPUI_FXC_PATH = $priorFxc
    Pop-Location
}

if ($exitCode -ne 0) { exit 1 }
exit 0
