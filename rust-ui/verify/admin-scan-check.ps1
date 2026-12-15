#requires -Version 7.0
<#
.SYNOPSIS
  Elevated real-disk verification for DashaoHuo (GPUI).

.DESCRIPTION
  Measures first-scan and snapshot-reuse times on the machine's fixed drives,
  captures the in-app "Scan details" drawer, and records snapshot headers
  (format version, admin flag, timestamps) from an isolated config directory.
  Nothing is written into the user's real APPDATA DashaoHuo directory.

  When started from a non-elevated shell the script relaunches itself elevated
  (one UAC prompt) unless -AllowNonAdmin is given. -AllowNonAdmin is only for
  dry-running the mechanics: the app then runs in directory-scan mode and the
  report is marked admin=false.

  Evidence goes to -OutDir (default dist/verify/admin/): report-latest.json,
  report-latest.txt, cold-main.png, cold-scan-info.png, warm-main.png,
  warm-scan-info.png. Fill the numbers shown in the screenshots into
  rust-ui/verify/manual-checklist.md.

.PARAMETER ExePath
  Path to DashaoHuo.exe. Defaults to dist/DashaoHuo-GPUI-win-x64/DashaoHuo.exe,
  falling back to dist/DashaoHuo-GPUI-A11y-win-x64/DashaoHuo.exe.

.PARAMETER AllowNonAdmin
  Dry-run without elevation (directory-scan fallback; results are not valid
  admin evidence).

.PARAMETER KeepRunning
  Leave the app open after the cold run so you can take extra screenshots.
#>
[CmdletBinding()]
param(
    [string]$ExePath = '',
    [string]$ConfigDir = '',
    [string]$OutDir = '',
    [int]$WaitSeconds = 300,
    [switch]$AllowNonAdmin,
    [switch]$KeepRunning,
    [switch]$Elevated
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Set-Location $root

function Quote([string]$value) { return '"' + $value + '"' }

if (-not $ExePath) {
    $candidates = @(
        (Join-Path $root 'dist\DashaoHuo-GPUI-win-x64\DashaoHuo.exe'),
        (Join-Path $root 'dist\DashaoHuo-GPUI-A11y-win-x64\DashaoHuo.exe')
    )
    $ExePath = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $ExePath -or -not (Test-Path $ExePath)) { throw 'DashaoHuo.exe not found. Build it first with rust-ui/check.ps1 -Package or pass -ExePath.' }
$ExePath = (Resolve-Path $ExePath).Path
if (-not $ConfigDir) { $ConfigDir = Join-Path $root 'dist\verify\admin\config' }
if (-not $OutDir) { $OutDir = Join-Path $root 'dist\verify\admin' }
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

$isAdmin = Test-Admin
if (-not $isAdmin -and -not $AllowNonAdmin) {
    if ($Elevated) { throw 'Elevation did not take effect.' }
    Write-Host 'Requesting administrator privileges (UAC prompt)...'
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Quote $PSCommandPath), '-Elevated', '-WaitSeconds', "$WaitSeconds")
    if ($ExePath) { $argList += @('-ExePath', (Quote $ExePath)) }
    if ($ConfigDir) { $argList += @('-ConfigDir', (Quote $ConfigDir)) }
    if ($OutDir) { $argList += @('-OutDir', (Quote $OutDir)) }
    if ($KeepRunning) { $argList += '-KeepRunning' }
    try {
        $p = Start-Process -FilePath 'pwsh' -Verb RunAs -Wait -PassThru -ArgumentList $argList
    } catch {
        Write-Host "Elevation was cancelled or failed: $($_.Exception.Message)"
        Write-Host 'Re-run this script from an elevated PowerShell, or pass -AllowNonAdmin for a non-admin dry run.'
        exit 3
    }
    $code = $p.ExitCode
    foreach ($name in @('report-latest.txt', 'report-latest.json')) {
        $f = Join-Path $OutDir $name
        if (Test-Path $f) { Write-Host "--- $name ---"; Get-Content -Encoding UTF8 $f }
    }
    exit $code
}

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
if (-not ('AdminScanWin' -as [type])) {
    Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class AdminScanWin {
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
    public struct RECT { public int L, T, R, B; }
}
"@
}

function Save-Shot([IntPtr]$hwnd, [string]$path) {
    if ([AdminScanWin]::IsIconic($hwnd)) { [void][AdminScanWin]::ShowWindow($hwnd, 9); Start-Sleep -Milliseconds 400 }
    $prior = [AdminScanWin]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try {
        $r = New-Object AdminScanWin+RECT
        [void][AdminScanWin]::GetClientRect($hwnd, [ref]$r)
        if ($r.R -le 0 -or $r.B -le 0) { return $false }
        $bmp = New-Object System.Drawing.Bitmap($r.R, $r.B)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $dc = $g.GetHdc()
        try { [void][AdminScanWin]::PrintWindow($hwnd, $dc, 3) } finally { $g.ReleaseHdc($dc) }
        $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose(); $bmp.Dispose()
        return $true
    } finally {
        [void][AdminScanWin]::SetThreadDpiAwarenessContext($prior)
    }
}

function Get-MainWindow([int]$procId, [int]$timeoutSec) {
    $end = (Get-Date).AddSeconds($timeoutSec)
    while ((Get-Date) -lt $end) {
        $p = Get-Process -Id $procId -ErrorAction SilentlyContinue
        if (-not $p) { return $null }
        $p.Refresh()
        if ($p.MainWindowHandle -ne [IntPtr]::Zero -and $p.MainWindowTitle -match '大扫货|Dashao Huo') {
            # The startup progress window shares the title; the main window is much wider.
            $r = New-Object AdminScanWin+RECT
            if ([AdminScanWin]::GetWindowRect($p.MainWindowHandle, [ref]$r)) {
                if (($r.R - $r.L) -ge 900 -and ($r.B - $r.T) -ge 500) { return $p }
            }
        }
        Start-Sleep -Milliseconds 150
    }
    return $null
}

function Get-SnapshotInfo([string]$dir) {
    $index = Join-Path $dir 'rust-index'
    $out = @()
    if (-not (Test-Path $index)) { return $out }
    foreach ($f in Get-ChildItem -Path $index -Filter '*.bin' -File -ErrorAction SilentlyContinue | Sort-Object Name) {
        $bytes = [System.IO.File]::ReadAllBytes($f.FullName)
        $item = [ordered]@{
            name = $f.Name
            bytes = $f.Length
            modified = $f.LastWriteTime.ToString('o')
        }
        if ($bytes.Length -ge 9 -and [System.Text.Encoding]::ASCII.GetString($bytes, 0, 6) -eq 'DSHIDX' -and $bytes[6] -eq 0) {
            $item.version = [int]$bytes[7]
            $off = 8
            if ($bytes[7] -in 2,3,4) { $item.admin = [bool]$bytes[8]; $off = 9 }
            if ($bytes.Length -ge $off + 52) {
                $item.scanTime = [BitConverter]::ToInt64($bytes, $off + 40)
                $item.dirs = [BitConverter]::ToUInt32($bytes, $off + 48)
            }
        }
        $out += $item
    }
    return $out
}

function Open-ScanDetails([IntPtr]$hwnd) {
    try {
        $win = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
        $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'scan-info')
        $btn = $win.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
        if (-not $btn) { return $false }
        $btn.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
        Start-Sleep -Milliseconds 900
        return $true
    } catch {
        return $false
    }
}

function Close-App([int]$procId, [IntPtr]$hwnd) {
    try { [void][AdminScanWin]::SetForegroundWindow($hwnd) } catch {}
    $p = Get-Process -Id $procId -ErrorAction SilentlyContinue
    if (-not $p) { return }
    try { [void]$p.CloseMainWindow() } catch {}
    for ($i = 0; $i -lt 40; $i++) {
        if (-not (Get-Process -Id $procId -ErrorAction SilentlyContinue)) { return }
        Start-Sleep -Milliseconds 150
    }
    Stop-Process -Id $procId -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 300
}

# Fresh, isolated config so the cold run really has no snapshot.
if (Test-Path $ConfigDir) {
    $resolved = (Resolve-Path $ConfigDir).Path
    if ($resolved.Length -lt 6 -or $resolved -match '^[A-Za-z]:\\?$') { throw "Refusing to delete suspicious ConfigDir: $resolved" }
    Remove-Item -Recurse -Force $resolved
}
New-Item -ItemType Directory -Force $ConfigDir | Out-Null
$ConfigDir = (Resolve-Path $ConfigDir).Path
$env:DASHAOHUO_CONFIG_DIR = $ConfigDir

$version = (Get-Item $ExePath).VersionInfo
$report = [ordered]@{
    generatedAt = (Get-Date).ToString('o')
    admin = $isAdmin
    mode = if ($isAdmin) { 'elevated' } else { 'non-admin dry run (directory fallback)' }
    exe = $ExePath
    exeVersion = $version.FileVersion
    exeProduct = $version.ProductName
    configDir = $ConfigDir
    waitSeconds = $WaitSeconds
    cold = $null
    warm = $null
    warnings = @()
}

function Invoke-Run([string]$label, [bool]$keepOpen) {
    $launchArgs = @()
    if (-not $isAdmin) { $launchArgs += '--no-elevate' }
    $t0 = Get-Date
    $p = Start-Process -FilePath $ExePath -ArgumentList $launchArgs -PassThru
    $win = Get-MainWindow -procId $p.Id -timeoutSec $WaitSeconds
    if (-not $win) {
        Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        throw "$label run: main window did not appear within $WaitSeconds s"
    }
    $elapsed = [int]((Get-Date) - $t0).TotalMilliseconds
    Start-Sleep -Milliseconds 1500
    $hwnd = $win.MainWindowHandle
    $shotMain = Save-Shot $hwnd (Join-Path $OutDir "$label-main.png")
    $details = Open-ScanDetails $hwnd
    if (-not $details) { $report.warnings += "$label run: could not invoke the scan-details drawer via UI Automation; take the screenshot manually." }
    $shotInfo = $false
    if ($details) { Start-Sleep -Milliseconds 300; $shotInfo = Save-Shot $hwnd (Join-Path $OutDir "$label-scan-info.png") }
    $snapshots = Get-SnapshotInfo $ConfigDir
    $entry = [ordered]@{
        startToMainWindowMs = $elapsed
        startedAt = $t0.ToString('o')
        mainWindowTitle = $win.MainWindowTitle
        mainWindowShot = if ($shotMain) { "$label-main.png" } else { $null }
        scanDetailsShot = if ($shotInfo) { "$label-scan-info.png" } else { $null }
        scanDetailsOpened = $details
        snapshots = $snapshots
    }
    if (-not $keepOpen) { Close-App $p.Id $hwnd }
    return $entry
}

$report.cold = Invoke-Run 'cold' $KeepRunning
if (-not $KeepRunning) {
    $report.warm = Invoke-Run 'warm' $false
}

$jsonPath = Join-Path $OutDir 'report-latest.json'
$report | ConvertTo-Json -Depth 8 | Set-Content -Encoding UTF8 $jsonPath

$lines = @()
$lines += '管理员实盘扫描核对（见 rust-ui/verify/manual-checklist.md 第 1 节）'
$lines += "时间: $($report.generatedAt)"
$lines += "运行方式: $($report.mode)"
$lines += "EXE: $($report.exe) (版本 $($report.exeVersion))"
$lines += "隔离配置目录: $($report.configDir)"
$lines += ''
$lines += "冷启动（无快照）到主窗口出现: $($report.cold.startToMainWindowMs) ms；快照: $(($report.cold.snapshots | ForEach-Object { "$($_.name) v$($_.version) admin=$($_.admin) dirs=$($_.dirs) size=$($_.bytes)" }) -join '; ')"
if ($report.warm) {
    $lines += "热启动（复用快照）到主窗口出现: $($report.warm.startToMainWindowMs) ms；快照: $(($report.warm.snapshots | ForEach-Object { "$($_.name) v$($_.version) admin=$($_.admin) dirs=$($_.dirs) size=$($_.bytes)" }) -join '; ')"
}
$lines += ''
$lines += '请查看同目录截图并把「扫描方式 / 扫描耗时 / 扫描项数 / 跳过或不可读 / 当前权限」填进 manual-checklist.md 表 1：'
$lines += '  - cold-main.png / cold-scan-info.png'
$lines += '  - warm-main.png / warm-scan-info.png'
if ($report.warnings.Count -gt 0) { $lines += ''; $lines += '警告:'; $lines += ($report.warnings | ForEach-Object { "  - $_" }) }
$txtPath = Join-Path $OutDir 'report-latest.txt'
$lines | Set-Content -Encoding UTF8 $txtPath
$lines | ForEach-Object { Write-Host $_ }
Write-Host ''
Write-Host "Report: $txtPath"
exit 0
