#requires -Version 7.0
<#
.SYNOPSIS
  Elevated real-disk timing of the WPF reference build (baseline for DashaoHuo GPUI).

.DESCRIPTION
  Measures the WPF HEAD reference build on the machine's fixed drives from an
  isolated config directory. The WPF window first appears as a small 420x154
  launch panel; the real workspace (>=900x500) is revealed only after the first
  scan finishes. So "scanDoneMs" for C: is the time from launch until the
  workspace is visible (it includes the C: scan plus the 280 ms reveal), and
  mainWindowMs is the time until the launch panel appears. For D: it is the
  time from clicking the D: drive button until the list is repopulated. The
  full UI Automation tree is dumped after each completed scan so totals can be
  compared with the GPUI build.

  The WPF HEAD build only runs in an elevated session; started from a
  non-elevated shell it exits before opening its main window. This script
  relaunches itself elevated (one UAC prompt) unless -AllowNonAdmin is given.
  -AllowNonAdmin only dry-runs the failure handling and is not valid evidence.

  Evidence goes to -OutDir (default dist/verify/manual/admin/):
  wpf-report-latest.json, wpf-report-latest.txt, wpf-launch.png, wpf-C-uia.txt,
  wpf-D-uia.txt, wpf-C.png, wpf-D.png. Compare with the GPUI run from admin-scan-check.ps1
  and record the differences in dist/verify/manual/admin/diff.md.

.PARAMETER ExePath
  Path to a WPF HEAD build (AiDiskCleaner.exe). Defaults to the clean-HEAD
  build dist/DashaoHuo-HEAD-win-x64/AiDiskCleaner.exe, then the motion builds
  dist/DashaoHuo-Motion-Rounded-win-x64 and dist/DashaoHuo-Motion-win-x64
  (built from a dirty worktree, so not the canonical baseline).

.PARAMETER AllowNonAdmin
  Dry-run the mechanics without elevation. The WPF HEAD build exits before
  showing a window in this mode, so no timing evidence is produced.
#>
[CmdletBinding()]
param(
    [string]$ExePath = '',
    [string]$ConfigDir = '',
    [string]$OutDir = '',
    [int]$WaitSeconds = 300,
    [int]$ScanTimeoutSeconds = 240,
    [switch]$AllowNonAdmin,
    [switch]$Elevated
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Set-Location $root

function Quote([string]$value) { return '"' + $value + '"' }

if (-not $ExePath) {
    $candidates = @(
        (Join-Path $root 'dist\DashaoHuo-HEAD-win-x64\AiDiskCleaner.exe'),
        (Join-Path $root 'dist\DashaoHuo-Motion-Rounded-win-x64\AiDiskCleaner.exe'),
        (Join-Path $root 'dist\DashaoHuo-Motion-win-x64\AiDiskCleaner.exe')
    )
    $ExePath = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $ExePath -or -not (Test-Path $ExePath)) { throw 'WPF reference build (AiDiskCleaner.exe) not found. Pass -ExePath <path to a WPF HEAD build>.' }
$ExePath = (Resolve-Path $ExePath).Path
if (-not $ConfigDir) { $ConfigDir = Join-Path $root 'dist\verify\manual\admin\wpf-config' }
if (-not $OutDir) { $OutDir = Join-Path $root 'dist\verify\manual\admin' }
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
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Quote $PSCommandPath), '-Elevated', '-WaitSeconds', "$WaitSeconds", '-ScanTimeoutSeconds', "$ScanTimeoutSeconds")
    if ($ExePath) { $argList += @('-ExePath', (Quote $ExePath)) }
    if ($ConfigDir) { $argList += @('-ConfigDir', (Quote $ConfigDir)) }
    if ($OutDir) { $argList += @('-OutDir', (Quote $OutDir)) }
    try {
        $p = Start-Process -FilePath 'pwsh' -Verb RunAs -Wait -PassThru -ArgumentList $argList
    } catch {
        Write-Host "Elevation was cancelled or failed: $($_.Exception.Message)"
        Write-Host 'Re-run this script from an elevated PowerShell, or pass -AllowNonAdmin for a non-admin dry run.'
        exit 3
    }
    $code = $p.ExitCode
    foreach ($name in @('wpf-report-latest.txt', 'wpf-report-latest.json')) {
        $f = Join-Path $OutDir $name
        if (Test-Path $f) { Write-Host "--- $name ---"; Get-Content -Encoding UTF8 $f }
    }
    exit $code
}

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
if (-not ('WpfAdminWin' -as [type])) {
    Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class WpfAdminWin {
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
    public struct RECT { public int L, T, R, B; }
}
"@
}

function Save-Shot([IntPtr]$hwnd, [string]$path) {
    if ($hwnd -eq [IntPtr]::Zero) { return $false }
    try {
        if ([WpfAdminWin]::IsIconic($hwnd)) { [void][WpfAdminWin]::ShowWindow($hwnd, 9); Start-Sleep -Milliseconds 400 }
        $prior = [WpfAdminWin]::SetThreadDpiAwarenessContext([IntPtr](-4))
        # SetForegroundWindow is often refused for a background process; putting
        # the window on top for a moment makes CopyFromScreen capture the app even
        # when another window (browser, editor) covers it. Restore afterwards.
        $SWP_NOSIZE = 0x1; $SWP_NOMOVE = 0x2; $SWP_SHOWWINDOW = 0x40
        [void][WpfAdminWin]::SetWindowPos($hwnd, [IntPtr](-1), 0, 0, 0, 0, ($SWP_NOSIZE -bor $SWP_NOMOVE -bor $SWP_SHOWWINDOW))
        try {
            [void][WpfAdminWin]::SetForegroundWindow($hwnd)
            Start-Sleep -Milliseconds 600
            $r = New-Object WpfAdminWin+RECT
            if (-not [WpfAdminWin]::GetWindowRect($hwnd, [ref]$r)) { return $false }
            $w = $r.R - $r.L; $h = $r.B - $r.T
            if ($w -le 0 -or $h -le 0) { return $false }
            $bmp = New-Object System.Drawing.Bitmap($w, $h)
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            try { $g.CopyFromScreen($r.L, $r.T, 0, 0, (New-Object System.Drawing.Size($w, $h))) } finally { $g.Dispose() }
            $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
            $bmp.Dispose()
            return $true
        } finally {
            [void][WpfAdminWin]::SetWindowPos($hwnd, [IntPtr](-2), 0, 0, 0, 0, ($SWP_NOSIZE -bor $SWP_NOMOVE))
            [void][WpfAdminWin]::SetThreadDpiAwarenessContext($prior)
        }
    } catch {
        return $false
    }
}

function Get-AppWindow([int]$procId) {
    # Any size: the first window is the 420x154 launch panel. The workspace is
    # the same window, resized to >=900x500 once the first scan finishes.
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $procId)
    try { $wins = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $cond) } catch { return $null }
    foreach ($w in $wins) {
        try {
            if ($w.Current.ControlType.ProgrammaticName -ne 'ControlType.Window') { continue }
            if ($w.Current.Name -notmatch '大扫货|Dashao Huo') { continue }
            return $w
        } catch {}
    }
    return $null
}

function Dump-Uia($rootEl, [string]$path) {
    $all = $rootEl.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    $lines = New-Object System.Collections.Generic.List[string]
    foreach ($el in $all) {
        try {
            $ct = $el.Current.ControlType.ProgrammaticName -replace 'ControlType\.', ''
            $name = ($el.Current.Name -replace '\r?\n', ' / ')
            $aid = $el.Current.AutomationId
            $cls = $el.Current.ClassName
            $r = $el.Current.BoundingRectangle
            $lines.Add(("{0}|{1}|{2}|{3}|{4},{5},{6},{7}" -f $ct, $name, $aid, $cls, [int]$r.X, [int]$r.Y, [int]$r.Width, [int]$r.Height))
        } catch {}
    }
    Set-Content -LiteralPath $path -Value $lines -Encoding UTF8
    return $lines.Count
}

function Get-ScanState($rootEl) {
    $state = @{ scanning = $false; progress = ''; rows = 0; counters = '' }
    try {
        $all = $rootEl.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    } catch {
        return $state
    }
    foreach ($el in $all) {
        try {
            $aid = $el.Current.AutomationId
            $nm = $el.Current.Name
            if ($aid -eq 'StopButton' -and $nm -eq '停止') { $state.scanning = $true }
            if ($aid -eq 'ScanProgressText') { $state.progress = $nm }
            if ($aid -eq 'TaskCounters') { $state.counters = $nm }
            if ($el.Current.ControlType.ProgrammaticName -eq 'ControlType.DataItem') { $state.rows++ }
        } catch {}
    }
    return $state
}

function Wait-Scan($rootEl, [string]$label, [DateTime]$started, $baseline, [int]$procId) {
    $lastSig = ''
    $lastLog = 0
    $sawBusy = $false
    $doneMs = -1
    while ($true) {
        Start-Sleep -Milliseconds 500
        if ($procId -gt 0 -and -not (Get-Process -Id $procId -ErrorAction SilentlyContinue)) { Write-Host "$label process exited before the scan finished"; break }
        $st = Get-ScanState $rootEl
        try { $rect = $rootEl.Current.BoundingRectangle } catch { Write-Host "$label window element is gone"; break }
        $elapsed = [int]((Get-Date) - $started).TotalMilliseconds
        $sig = "$($st.scanning)|$($st.progress)|rows=$($st.rows)|$([int]($rect.Width / 10))x$([int]($rect.Height / 10))"
        if ($sig -ne $lastSig -or ($elapsed - $lastLog) -ge 10000) {
            $lastSig = $sig; $lastLog = $elapsed
            Write-Host "$label t=${elapsed}ms busy=$($st.scanning) rows=$($st.rows) window=$([int]$rect.Width)x$([int]$rect.Height) counters=$($st.counters) scan=$($st.progress)"
        }
        if ($st.scanning) { $sawBusy = $true }
        $changed = ($st.rows -ne $baseline.rows -or $st.counters -ne $baseline.counters)
        $workspace = ($rect.Width -ge 900 -and $rect.Height -ge 500)
        # Done when the workspace is visible, the list holds rows and no scan is
        # running. HEAD shows only a 420x154 launch panel until the first scan ends;
        # v4.2.0 shows the workspace right away (rows are the two drive cards while
        # scanning). Either way: workspace + rows + idle + (scan seen | list changed | quiet 10 s).
        if ($workspace -and -not $st.scanning -and $st.rows -gt 0 -and ($sawBusy -or $changed -or $elapsed -gt 10000)) { $doneMs = $elapsed; break }
        if ($elapsed -gt $ScanTimeoutSeconds * 1000) { break }
    }
    return $doneMs
}

function Find-Button($rootEl, [string]$name) {
    $cond = New-Object System.Windows.Automation.AndCondition(
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)),
        (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)))
    return $rootEl.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
}

function Close-App([int]$procId, [IntPtr]$hwnd) {
    try { if ($hwnd -ne [IntPtr]::Zero) { [void][WpfAdminWin]::SetForegroundWindow($hwnd) } } catch {}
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

# Fresh, isolated config so this really is a first scan.
if (Test-Path $ConfigDir) {
    $resolved = (Resolve-Path $ConfigDir).Path
    if ($resolved.Length -lt 6 -or $resolved -match '^[A-Za-z]:\\?$') { throw "Refusing to delete suspicious ConfigDir: $resolved" }
    Remove-Item -Recurse -Force $resolved
}
New-Item -ItemType Directory -Force $ConfigDir | Out-Null
$ConfigDir = (Resolve-Path $ConfigDir).Path
$env:DASHAOHUO_CONFIG_DIR = $ConfigDir

$version = (Get-Item $ExePath).VersionInfo
$warnings = New-Object System.Collections.Generic.List[string]
$report = [ordered]@{
    generatedAt = (Get-Date).ToString('o')
    admin = $isAdmin
    mode = if ($isAdmin) { 'elevated' } else { 'non-admin dry run (not valid evidence)' }
    exe = $ExePath
    exeVersion = $version.FileVersion
    exeProduct = $version.ProductName
    configDir = $ConfigDir
    waitSeconds = $WaitSeconds
    scanTimeoutSeconds = $ScanTimeoutSeconds
    ok = $false
    failure = $null
    mainWindowMs = $null
    launchScreenshot = $null
    c = $null
    d = $null
    warnings = @()
}

function Write-Report {
    $report.warnings = @($warnings)
    $jsonPath = Join-Path $OutDir 'wpf-report-latest.json'
    $textPath = Join-Path $OutDir 'wpf-report-latest.txt'
    ($report | ConvertTo-Json -Depth 6) | Set-Content -LiteralPath $jsonPath -Encoding UTF8
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add("generatedAt: $($report.generatedAt)")
    $lines.Add("mode: $($report.mode)")
    $lines.Add("exe: $($report.exe) (version $($report.exeVersion))")
    $lines.Add("configDir: $($report.configDir)")
    if (-not $report.ok) { $lines.Add("FAILED: $($report.failure)") }
    if ($null -ne $report.mainWindowMs) { $lines.Add("mainWindowMs (launch panel): $($report.mainWindowMs)") }
    if ($report.launchScreenshot) { $lines.Add("launchScreenshot: $($report.launchScreenshot)") }
    foreach ($phase in @('c', 'd')) {
        $entry = $report[$phase]
        if (-not $entry) { continue }
        $label = $phase.ToUpper() + ':'
        $lines.Add("$label scanDoneMs=$($entry.scanDoneMs) rows=$($entry.rows) counters=$($entry.counters)")
        if ($entry.settledCounters -and $entry.settledCounters -ne $entry.counters) { $lines.Add("$label settledCounters=$($entry.settledCounters)") }
        $lines.Add("$label uiaDump=$($entry.uiaDump) screenshot=$($entry.screenshot)")
    }
    foreach ($w in @($report.warnings)) { $lines.Add("warning: $w") }
    $lines | Set-Content -LiteralPath $textPath -Encoding UTF8
    Write-Host '--- wpf-report-latest.txt ---'
    $lines | ForEach-Object { Write-Host $_ }
}

Write-Host "Launching WPF reference build: $ExePath"
$t0 = Get-Date
$launchArgs = @('--no-elevate')
$p = Start-Process -FilePath $ExePath -ArgumentList $launchArgs -PassThru
$deadline = (Get-Date).AddSeconds($WaitSeconds)
$rootEl = $null
$launchMs = $null
while ((Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 300
    if ($p.HasExited) { break }
    $rootEl = Get-AppWindow $p.Id
    if ($rootEl) { $launchMs = [int]((Get-Date) - $t0).TotalMilliseconds; break }
}

if (-not $rootEl) {
    try { [void]$p.WaitForExit(2000) } catch {}
    $exited = $p.HasExited
    $exitCode = $null
    if ($exited) { try { $exitCode = $p.ExitCode } catch {} }
    if (-not $exited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    $report.failure = "The WPF reference build did not open its main window (process exited=$exited, exitCode=$exitCode)."
    if (-not $isAdmin) {
        $report.failure += ' WPF HEAD runs only when elevated; without administrator rights (or with --no-elevate) it exits before showing a window. This was a -AllowNonAdmin dry run.'
        Write-Host 'The WPF HEAD build requires administrator rights: without them (or with --no-elevate) it exits before showing a window.'
        Write-Host 'This was a -AllowNonAdmin dry run; run again from an elevated PowerShell or let the script request UAC.'
    }
    Write-Report
    exit 2
}

$hwnd = [IntPtr]$rootEl.Current.NativeWindowHandle
$report.mainWindowMs = $launchMs
Write-Host "pid=$($p.Id) launchWindowMs=$launchMs title=$($rootEl.Current.Name)"

# Capture the small launch panel (420x154) while the C: scan runs. HEAD reveals
# the workspace only after that scan; v4.2.0 shows the workspace right away.
# Either way C: done = workspace visible + list populated + no scan running.
$cBaseline = Get-ScanState $rootEl
Start-Sleep -Milliseconds 1500
$launchShot = Save-Shot $hwnd (Join-Path $OutDir 'wpf-launch.png')
$report.launchScreenshot = if ($launchShot) { 'wpf-launch.png' } else { $null }
if (-not $launchShot) { $warnings.Add('wpf-launch.png could not be captured; continuing.') }
$cMs = Wait-Scan $rootEl 'C' $t0 $cBaseline $p.Id
if ($cMs -lt 0) {
    $why = if (-not (Get-Process -Id $p.Id -ErrorAction SilentlyContinue)) { 'the WPF process exited during the C: scan' } else { "the C: scan did not finish within $ScanTimeoutSeconds s" }
    $report.failure = "C: scan failed: $why; no timing evidence."
    $warnings.Add($report.failure)
    Close-App $p.Id $hwnd
    Write-Report
    exit 2
}
Start-Sleep -Milliseconds 1200
$cState = Get-ScanState $rootEl
$settle = (Get-Date).AddSeconds(6)
while ($cState.rows -eq 0 -and (Get-Date) -lt $settle) { Start-Sleep -Milliseconds 500; $cState = Get-ScanState $rootEl }
$cDump = Join-Path $OutDir 'wpf-C-uia.txt'
$cUia = Dump-Uia $rootEl $cDump
$cShot = Save-Shot $hwnd (Join-Path $OutDir 'wpf-C.png')
if (-not $cShot) { $warnings.Add('wpf-C.png could not be captured; the UI Automation dump still holds the counters.') }
$report.c = [ordered]@{
    scanDoneMs = if ($cMs -ge 0) { $cMs } else { $null }
    rows = $cState.rows
    counters = $cState.counters
    settledCounters = $cState.counters
    progress = $cState.progress
    uiaDump = 'wpf-C-uia.txt'
    uiNodes = $cUia
    screenshot = if ($cShot) { 'wpf-C.png' } else { $null }
}

$dBtn = Find-Button $rootEl 'D:'
if (-not $dBtn) {
    $report.failure = 'The D: drive button was not found in the WPF main window; C: timings are in this report, D: was not measured.'
    $warnings.Add($report.failure)
    Write-Report
    Close-App $p.Id $hwnd
    exit 3
}
$td = Get-Date
$dBtn.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
Write-Host "invoked D: at $($td.ToString('HH:mm:ss.fff'))"
$dBaseline = Get-ScanState $rootEl
$dMs = Wait-Scan $rootEl 'D' $td $dBaseline $p.Id
if ($dMs -lt 0) { $warnings.Add('D: scan did not finish within the timeout; the report may contain in-progress values.') }
Start-Sleep -Milliseconds 1500
$dState = Get-ScanState $rootEl
$dDump = Join-Path $OutDir 'wpf-D-uia.txt'
$dUia = Dump-Uia $rootEl $dDump
$dShot = Save-Shot $hwnd (Join-Path $OutDir 'wpf-D.png')
if (-not $dShot) { $warnings.Add('wpf-D.png could not be captured; the UI Automation dump still holds the counters.') }
$report.d = [ordered]@{
    scanDoneMs = if ($dMs -ge 0) { $dMs } else { $null }
    rows = $dState.rows
    counters = $dState.counters
    settledCounters = $dState.counters
    progress = $dState.progress
    uiaDump = 'wpf-D-uia.txt'
    uiNodes = $dUia
    screenshot = if ($dShot) { 'wpf-D.png' } else { $null }
}

$report.ok = ($cMs -ge 0 -and $dMs -ge 0)
if (-not $report.ok) { $report.failure = 'At least one scan phase timed out; see warnings and the UIA dumps.' }
Close-App $p.Id $hwnd
Write-Report
if ($report.ok) { Write-Host 'DONE: WPF baseline timing captured.'; exit 0 }
Write-Host 'DONE WITH WARNINGS: see wpf-report-latest.txt.'
exit 2
