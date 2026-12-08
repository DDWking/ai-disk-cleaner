[CmdletBinding()]
param(
    [string]$OutDir = "dist\release",
    [switch]$SkipTests
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$project = Join-Path $repoRoot 'src\AiDiskCleaner\AiDiskCleaner.csproj'
[xml]$projectXml = Get-Content -LiteralPath $project -Raw
$versionNode = $projectXml.SelectSingleNode('/Project/PropertyGroup/Version')
if ($null -eq $versionNode -or [string]::IsNullOrWhiteSpace($versionNode.InnerText)) {
    throw 'AiDiskCleaner.csproj is missing Version.'
}
$version = $versionNode.InnerText.Trim()
if ($version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][A-Za-z0-9.-]+)?$') {
    throw "Invalid release version: $version"
}
if ([string]::IsNullOrWhiteSpace($OutDir)) { throw 'OutDir must not be empty.' }
$outputRoot = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($OutDir, $repoRoot))
# Never clear an arbitrary caller-supplied directory to make room for a release.
if (Test-Path -LiteralPath $outputRoot) {
    if (!(Test-Path -LiteralPath $outputRoot -PathType Container) -or
        @(Get-ChildItem -LiteralPath $outputRoot -Force).Count -ne 0) {
        throw "OutDir must be a new or empty directory: $outputRoot"
    }
}

$stage = $null
Push-Location $repoRoot
try {
    # Build, test, checks and publish sequentially.
    & dotnet build AiDiskCleaner.sln -c Release --nologo
    if ($LASTEXITCODE -ne 0) { throw "Release build failed ($LASTEXITCODE)." }
    if (!$SkipTests) {
        & dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --nologo
        if ($LASTEXITCODE -ne 0) { throw "Release tests failed ($LASTEXITCODE)." }
    }

    [IO.Directory]::CreateDirectory($outputRoot) | Out-Null
    $stage = Join-Path $outputRoot ('.stage-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($stage) | Out-Null
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zipNames = @()
    foreach ($distribution in @('portable')) {
        $payload = Join-Path $stage $distribution
        $selfContained = 'true'
        & dotnet publish $project -c Release -r win-x64 --self-contained $selfContained `
            -p:DebugType=None -p:DebugSymbols=false --nologo -o $payload
        if ($LASTEXITCODE -ne 0) { throw "$distribution publish failed ($LASTEXITCODE)." }

        $exePath = Join-Path $payload 'AiDiskCleaner.exe'
        if (!(Test-Path -LiteralPath $exePath -PathType Leaf)) {
            throw "$distribution payload is missing AiDiskCleaner.exe"
        }
        $exeVer = (Get-Item -LiteralPath $exePath).VersionInfo.FileVersion
        if ([string]::IsNullOrWhiteSpace($exeVer) -or $exeVer -notlike "$version*") {
            throw "$distribution payload AiDiskCleaner.exe version mismatch (want $version*, got $exeVer)"
        }
        $rcPath = Join-Path $payload 'AiDiskCleaner.runtimeconfig.json'
        if (!(Test-Path -LiteralPath $rcPath -PathType Leaf) -or
            (Get-Content -LiteralPath $rcPath -Raw) -notmatch 'includedFrameworks') {
            throw "$distribution payload is not self-contained ($rcPath)"
        }
        foreach ($forbidden in @('UninstallTools.dll', 'Microsoft.Data.Sqlite.dll', 'StoreAppHelper.exe', 'SteamHelper.exe', 'THIRD-PARTY\BCUninstaller')) {
            if (Test-Path -LiteralPath (Join-Path $payload $forbidden)) {
                throw "$distribution payload must not include removed artifact: $forbidden"
            }
        }

        $zipName = "AiDiskCleaner-v$version-win-x64-$distribution.zip"
        [IO.Compression.ZipFile]::CreateFromDirectory($payload, (Join-Path $stage $zipName),
            [IO.Compression.CompressionLevel]::Optimal, $false)
        $zipNames += $zipName
    }

    foreach ($zipName in $zipNames) {
        Move-Item -LiteralPath (Join-Path $stage $zipName) -Destination (Join-Path $outputRoot $zipName)
    }
    $hashLines = foreach ($zipName in $zipNames) {
        $hash = (Get-FileHash -LiteralPath (Join-Path $outputRoot $zipName) -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $zipName"
    }
    $sumsPath = Join-Path $outputRoot 'SHA256SUMS.txt'
    [IO.File]::WriteAllText($sumsPath, ($hashLines -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
    foreach ($line in [IO.File]::ReadAllLines($sumsPath)) {
        if ($line -cnotmatch '^([0-9a-f]{64})  (.+)$' -or $Matches[2] -notin $zipNames) {
            throw "Invalid SHA256SUMS entry: $line"
        }
        $expected = $Matches[1]
        $zipName = $Matches[2]
        $zipPath = Join-Path $outputRoot $zipName
        if ((Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant() -cne $expected) {
            throw "SHA256 verification failed: $zipName"
        }
        Write-Host "$zipName | $((Get-Item -LiteralPath $zipPath).Length) bytes | SHA256 verified: $expected"
    }
    Write-Host "SHA256SUMS.txt | $((Get-Item -LiteralPath $sumsPath).Length) bytes | Output: $outputRoot"
    if (!$SkipTests) {
        & pwsh -NoProfile -ExecutionPolicy Bypass -File (Join-Path $repoRoot 'tools\run-all-checks.ps1')
        if ($LASTEXITCODE -ne 0) { throw "Offline checks failed ($LASTEXITCODE)." }
    }
}
finally {
    try {
        if ($null -ne $stage -and (Test-Path -LiteralPath $stage)) {
            $resolvedStage = (Get-Item -LiteralPath $stage).FullName
            if ([IO.Path]::GetDirectoryName($resolvedStage) -ne $outputRoot -or
                (Get-Item -LiteralPath $stage).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
                throw 'Refusing to remove a staging directory outside OutDir or through a reparse point.'
            }
            Remove-Item -LiteralPath $resolvedStage -Recurse -Force
        }
    }
    finally { Pop-Location }
}
