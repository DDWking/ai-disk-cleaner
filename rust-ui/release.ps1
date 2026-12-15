#requires -Version 7.0
<#
.SYNOPSIS
    Builds, verifies and packages the Rust/GPUI portable release for the gpui-v<version> tag family.

.DESCRIPTION
    Separate from the WPF release path (scripts/release.ps1 + .github/workflows/release.yml), which
    keeps owning v*.*.* tags. This script is called by .github/workflows/gpui-release.yml and may be
    run locally. It never creates or pushes git tags or GitHub releases; the workflow does that.

    Steps:
      1. Read [package] version from rust-ui/Cargo.toml (currently 0.1.0), validate it is semver.
      2. Tag contract: expected tag is "gpui-v<version>". If -Tag is supplied it must match exactly.
      3. OutDir (default dist\release-gpui-v<version>) must be new or empty; nothing else is deleted.
      4. Unless -SkipChecks, run rust-ui/check.ps1 (toolchain, fmt, clippy, test, build).
      5. Run rust-ui/package.ps1 (no switches) -> dist\DashaoHuo-GPUI-win-x64.
      6. Validate the packaged exe: > 10 MB, FileVersion starts with <version>, ProductName 大扫货.
      7. Stage an explicit payload allowlist: DashaoHuo.exe, README.md, LICENSE, Lucide-LICENSE.txt.
         MIGRATION.md stays in the dev folder and is intentionally NOT shipped in the end-user zip.
      8. Zip the payload flat as DashaoHuo-GPUI-v<version>-win-x64-portable.zip, verify the zip
         entries, write SHA256SUMS.txt ("<sha256>  <zipname>", LF, UTF-8 without BOM), re-read and
         re-hash to verify it, then move only the zip and SHA256SUMS.txt into OutDir.
      9. Print the final archive size/hash and "RELEASE READY | tag: ...".

    Local offline builds: when dist\rust-env.ps1 exists (machine-specific, gitignored) it is
    dot-sourced first, matching rust-ui/check.ps1 and rust-ui/package.ps1. CI does not have it and
    provides the pinned toolchain + Windows SDK instead.

.PARAMETER OutDir
    Output directory for the portable zip and SHA256SUMS.txt. Default: dist\release-gpui-v<version>.
    Must not exist yet or must be empty; its contents are never deleted by this script.

.PARAMETER Tag
    Optional tag to verify. When provided (the workflow passes GITHUB_REF_NAME) it must equal
    "gpui-v<version>" from rust-ui/Cargo.toml, otherwise the script fails before doing any work.

.PARAMETER SkipChecks
    Skip rust-ui/check.ps1. Intended for local iterations only; the release workflow always runs
    check.ps1 as its own step first and then passes -SkipChecks to avoid running the gate twice.

.EXAMPLE
    pwsh -NoProfile -ExecutionPolicy Bypass -File rust-ui/release.ps1

.EXAMPLE
    pwsh -NoProfile -ExecutionPolicy Bypass -File rust-ui/release.ps1 -OutDir dist/release -Tag gpui-v0.1.0

.NOTES
    Requires PowerShell 7+. The Rust/GPUI preview stays version 0.1.0 (no -preview suffix in the
    tag/artifact names); "Preview" belongs in the release title/notes written by the workflow.
#>
[CmdletBinding()]
param(
    [string]$OutDir = '',
    [string]$Tag = '',
    [switch]$SkipChecks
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

function Get-CargoPackageVersion {
    param([Parameter(Mandatory)][string]$CargoTomlPath)
    if (!(Test-Path -LiteralPath $CargoTomlPath -PathType Leaf)) { throw "Missing $CargoTomlPath." }
    $text = Get-Content -LiteralPath $CargoTomlPath -Raw
    if ($text -notmatch '(?ms)^\[package\]\s*\r?\n(.*?)(?=^\[|\z)') {
        throw "rust-ui/Cargo.toml has no [package] table."
    }
    $packageSection = $Matches[1]
    if ($packageSection -notmatch '(?m)^\s*version\s*=\s*"([^"]+)"') {
        throw 'rust-ui/Cargo.toml [package] has no version = "..." entry.'
    }
    $version = $Matches[1]
    if ($version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][A-Za-z0-9.-]+)?$') {
        throw "rust-ui/Cargo.toml [package] version '$version' is not valid semver."
    }
    return $version
}

if (Test-Path -LiteralPath $localEnv -PathType Leaf) {
    Write-Host "loading local environment: $localEnv (gitignored)"
    . $localEnv
}

# 1. Version + tag contract.
$version = Get-CargoPackageVersion -CargoTomlPath (Join-Path $rustUi 'Cargo.toml')
$expectedTag = "gpui-v$version"
if ([string]::IsNullOrWhiteSpace($Tag)) {
    $effectiveTag = $expectedTag
    Write-Host "tag:  $effectiveTag (not supplied; derived from rust-ui/Cargo.toml version $version)"
} else {
    $effectiveTag = $Tag.Trim()
    if ($effectiveTag -cne $expectedTag) {
        throw "Tag mismatch: -Tag '$effectiveTag' must equal '$expectedTag' (rust-ui/Cargo.toml [package] version $version)."
    }
    Write-Host "tag:  $effectiveTag (matches rust-ui/Cargo.toml version $version)"
}

# 2. Output directory contract: must be new or empty; never clear an existing non-empty directory.
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path 'dist' "release-gpui-v$version"
}
$outputRoot = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($OutDir, $repoRoot))
if (Test-Path -LiteralPath $outputRoot) {
    if (!(Test-Path -LiteralPath $outputRoot -PathType Container)) {
        throw "OutDir exists and is not a directory: $outputRoot"
    }
    if (@(Get-ChildItem -LiteralPath $outputRoot -Force).Count -ne 0) {
        throw "OutDir must be new or empty: $outputRoot (refusing to clear existing contents)."
    }
}

$zipName = "DashaoHuo-GPUI-v$version-win-x64-portable.zip"
$sumsName = 'SHA256SUMS.txt'
$expectedNames = @('DashaoHuo.exe', 'README.md', 'LICENSE', 'Lucide-LICENSE.txt')
$expectedSorted = @($expectedNames | Sort-Object)
$devDir = Join-Path $repoRoot 'dist\DashaoHuo-GPUI-win-x64'

$stage = $null
$clock = [Diagnostics.Stopwatch]::StartNew()
Push-Location -LiteralPath $repoRoot
try {
    $fxc = Resolve-FxcPath
    if ($fxc) {
        if ([string]::IsNullOrWhiteSpace($env:GPUI_FXC_PATH)) { $env:GPUI_FXC_PATH = $fxc }
        Write-Host "fxc:  $fxc"
    } else {
        Write-Warning 'fxc.exe not found and GPUI_FXC_PATH is not set; build.rs will rely on rc.exe from PATH (Windows SDK required).'
    }

    # 3. Verification gate (unless explicitly skipped).
    if (!$SkipChecks) {
        Write-Host ""
        Write-Host "==> [checks] rust-ui/check.ps1" -ForegroundColor Cyan
        & (Join-Path $rustUi 'check.ps1')
        $checkCode = $LASTEXITCODE
        if ($checkCode -ne 0) { throw "Rust checks failed (rust-ui/check.ps1 exit code $checkCode)." }
    } else {
        Write-Host ""
        Write-Host "==> [checks] skipped (-SkipChecks); the caller is responsible for running rust-ui/check.ps1." -ForegroundColor DarkGray
    }

    # 4. Build + dev-folder package (package.ps1 writes dist\DashaoHuo-GPUI-win-x64).
    Write-Host ""
    Write-Host "==> [package] rust-ui/package.ps1 -> dist\DashaoHuo-GPUI-win-x64" -ForegroundColor Cyan
    & (Join-Path $rustUi 'package.ps1')
    $pkgCode = $LASTEXITCODE
    if ($pkgCode -ne 0) { throw "Package failed (rust-ui/package.ps1 exit code $pkgCode)." }

    # 5. Validate the packaged exe metadata.
    $exe = Join-Path $devDir 'DashaoHuo.exe'
    if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Packaged app is missing: $exe" }
    $exeItem = Get-Item -LiteralPath $exe
    if ($exeItem.Length -le 10MB) {
        throw "Packaged DashaoHuo.exe is unexpectedly small ($($exeItem.Length) bytes; expected > 10 MB)."
    }
    $exeVersion = [string]$exeItem.VersionInfo.FileVersion
    if ([string]::IsNullOrWhiteSpace($exeVersion) -or $exeVersion -notlike "$version*") {
        throw "Packaged DashaoHuo.exe FileVersion mismatch: expected $($version)*, got '$exeVersion'. Check rust-ui/Cargo.toml [package] version and that package.ps1 rebuilt the binary."
    }
    $productName = [string]$exeItem.VersionInfo.ProductName
    if ($productName -cne '大扫货') {
        throw "Packaged DashaoHuo.exe ProductName mismatch: expected '大扫货', got '$productName'."
    }
    Write-Host "exe:  $($exeItem.Length) bytes | FileVersion $exeVersion | ProductName $productName"

    # 6. Stage an explicit allowlist payload. MIGRATION.md is intentionally not shipped.
    [IO.Directory]::CreateDirectory($outputRoot) | Out-Null
    $stage = Join-Path $outputRoot ('.stage-' + [guid]::NewGuid().ToString('N'))
    $payload = Join-Path $stage 'payload'
    [IO.Directory]::CreateDirectory($payload) | Out-Null
    foreach ($name in $expectedNames) {
        $src = Join-Path $devDir $name
        if (!(Test-Path -LiteralPath $src -PathType Leaf)) { throw "Packaged payload is missing required file: $src" }
        Copy-Item -LiteralPath $src -Destination (Join-Path $payload $name)
    }
    $staged = @(Get-ChildItem -LiteralPath $payload -Force | ForEach-Object { $_.Name } | Sort-Object)
    if (($staged -join '|') -cne ($expectedSorted -join '|')) {
        throw "Staged payload does not match the allowlist (found: $($staged -join ', '); expected: $($expectedSorted -join ', '))."
    }
    Write-Host "payload: $($staged -join ', ') (MIGRATION.md excluded from end-user zip)"

    # 7. Flat zip + verify entries.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zipPath = Join-Path $stage $zipName
    [IO.Compression.ZipFile]::CreateFromDirectory($payload, $zipPath, [IO.Compression.CompressionLevel]::Optimal, $false)
    $archive = [IO.Compression.ZipFile]::OpenRead($zipPath)
    try {
        $entries = @($archive.Entries | ForEach-Object { $_.FullName } | Sort-Object)
    } finally {
        $archive.Dispose()
    }
    if (($entries -join '|') -cne ($expectedSorted -join '|')) {
        throw "Zip entries do not match the allowlist (found: $($entries -join ', '); expected: $($expectedSorted -join ', '))."
    }

    # 8. SHA256SUMS.txt: lowercase hash, two spaces, LF, UTF-8 without BOM; re-read + re-hash to verify.
    $hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $sumsPath = Join-Path $stage $sumsName
    [IO.File]::WriteAllText($sumsPath, ($hash + '  ' + $zipName + [char]10), [Text.UTF8Encoding]::new($false))
    $verified = $false
    foreach ($line in [IO.File]::ReadAllLines($sumsPath)) {
        if ($line -cnotmatch '^([0-9a-f]{64})  (.+)$') { throw "Invalid SHA256SUMS.txt entry: '$line'" }
        if ($Matches[2] -cne $zipName) { throw "SHA256SUMS.txt names '$($Matches[2])' but expected '$zipName'." }
        $actual = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -cne $Matches[1]) { throw "SHA256 verification failed for $zipName (file $actual vs sums $($Matches[1]))." }
        $verified = $true
    }
    if (!$verified) { throw 'SHA256SUMS.txt is empty.' }

    # 9. Move only the final artifacts into OutDir (stage keeps payload + leftovers for cleanup).
    $finalZip = Join-Path $outputRoot $zipName
    $finalSums = Join-Path $outputRoot $sumsName
    Move-Item -LiteralPath $zipPath -Destination $finalZip
    Move-Item -LiteralPath $sumsPath -Destination $finalSums

    $zipItem = Get-Item -LiteralPath $finalZip
    $sumsItem = Get-Item -LiteralPath $finalSums
    $clock.Stop()
    Write-Host ""
    Write-Host "$zipName | $($zipItem.Length) bytes | SHA256 verified: $hash"
    Write-Host "$sumsName | $($sumsItem.Length) bytes | Output: $outputRoot"
    Write-Host ""
    Write-Host ("RELEASE READY | tag: {0} | version: {1} | elapsed: {2:N1}s" -f $effectiveTag, $version, $clock.Elapsed.TotalSeconds) -ForegroundColor Green
    Write-Host "artifacts:"
    Write-Host "  $finalZip"
    Write-Host "  $finalSums"
    Write-Host "This script does not create or push tags or GitHub releases; the release workflow does that."
} finally {
    try {
        if ($null -ne $stage -and (Test-Path -LiteralPath $stage)) {
            # Stage is created directly under outputRoot; only remove it there and never through a reparse point.
            $stageItem = Get-Item -LiteralPath $stage -Force
            if ([IO.Path]::GetDirectoryName($stageItem.FullName) -ne $outputRoot -or
                $stageItem.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
                throw "Refusing to remove staging directory that is not directly under OutDir or is a reparse point: $($stageItem.FullName)"
            }
            Remove-Item -LiteralPath $stageItem.FullName -Recurse -Force
        }
    } finally {
        $env:GPUI_FXC_PATH = $priorFxc
        Pop-Location
    }
}
