#requires -Version 5.1
<#
.SYNOPSIS
    UIA (Windows UI Automation) probe for the Rust/GPUI 大扫货 (DashaoHuo) window.

.DESCRIPTION
    Launches an isolated app instance by default (or attaches with -Attach), waits for the MAIN
    window (1040x640+, title 大扫货) instead of the startup window (428x170, also titled 大扫货),
    enumerates UIA descendants and prints a readable inventory:
    ControlType / Name / AutomationId / ClassName / rect / IsEnabled / IsOffscreen / focusable /
    InvokePattern / patterns. Writes uia-<mode>.txt and uia-<mode>.json under dist\verify\a11y
    (override with -OutDir) and exits 0 only if all assertions passed.

    Modes:
      -Baseline   snapshot of the pre-accessibility build: expects exactly one app-provided
                  (AccessKit) control, the search Edit (Name 搜索当前目录), and no app Button
                  controls. The Win32 window-chrome nodes (TitleBar, MenuBar, system menu,
                  Minimize/Maximize/Close) are listed but excluded from app assertions (see
                  chromeFrameworkId). Run it against a pre-a11y exe, e.g.
                  dist\DashaoHuo-GPUI-Parity-win-x64\DashaoHuo.exe.
      (default)   strict gate for the accessibility pass. Expects the planned stable
                  AutomationIds + accessible names + roles (see expectations below), a minimum
                  descendant/button count, and smoke-tests one named Button via InvokePattern
                  (mouse-click fallback) by opening the 设置 drawer and closing it again.
      -ExpectFile overrides the strict expectations from a JSON file (same shape as the default
                  block in this script; any omitted top-level key falls back to the strict default;
                  set "interaction": null to disable the InvokePattern smoke test).
      -InventoryOnly  only dump the control inventory; no assertions, exit 0.

    Default launch: DashaoHuo.exe --sample 100k --no-elevate with DASHAOHUO_CONFIG_DIR pointing at a
    fresh temp directory, so no real files are scanned and keep/preferences/window placement do not
    touch the user's config. The process is closed in a finally block unless -KeepProcess is given.
    The probe never touches the WPF executable.

    The default strict expectations follow the a11y plan (dist/audit/a11y-inventory.md):
      search      Edit    Name 搜索当前目录 (placeholder-derived), NEW AutomationId 'search'
      preferences Button  Name 设置      AutomationId preferences   (InvokePattern required)
      ai-panel    Button  Name AI 用途识别 AutomationId ai-panel   (InvokePattern required)
      manage-keep Button  Name 白名单    AutomationId manage-keep (InvokePattern required)
      scan-info   Button  Name 扫描信息  AutomationId scan-info   (InvokePattern required)
      action      Button  Name 重新扫描 or 停止, AutomationId action (InvokePattern required)
      back        Button  Name 返回      AutomationId back       (Invoke not asserted)
      preview     Button  Name 清理预览  AutomationId preview    (InvokePattern must be absent while the basket is empty)
      clear       Button  Name 取消选择  AutomationId clear      (InvokePattern must be absent while the basket is empty)
    Not asserted in the fresh --sample window: deep/copies (not rendered for sample pages),
    recycle-confirm/sensitive-ack/retry-plan/stop-job/dismiss-job (only after selection+preview),
    purpose-* (only on real folders), AI panel internals, filter tabs (Tab role), rows (ListItem),
    checkboxes (CheckBox) and drive buttons (Tab role). "close" (关闭) is asserted by the
    interaction smoke test because the drawer only exists while a panel is open.

    Window chrome: nodes whose FrameworkId equals chromeFrameworkId (default "Win32": TitleBar,
    MenuBar, system menu, Minimize/Maximize/Close) are printed with App=False and excluded from
    app control/button counts, expected-control matching and interaction lookups. The JSON keeps
    appControlCount and chromeControlCount alongside the raw descendantCount. (On the current
    Parity exe the raw tree is 7 nodes: 6 Win32 chrome + 1 AccessKit Edit; the audit's "1 node"
    refers to the app-provided controls.)

    InvokePattern smoke test (-InvokeButton, default preferences; -NoInteraction to skip):
      * find the trigger button in the idle snapshot, invoke it via InvokePattern, wait for the
        drawer's close control (AutomationId close, Name 关闭); if InvokePattern is unavailable or
        does not open the drawer, fall back to a real mouse click at the control's rect center;
      * require the close control to support InvokePattern (Button role), invoke it, wait for it to
        disappear. This validates end-to-end UIA activation, not just markup.
      * -NoClickFallback disables the mouse fallback (InvokePattern only).
      * "Appeared" means on-screen with a non-zero rect; "closed" means the control is gone from the
        tree or offscreen/zero-size (WPF keeps a collapsed peer offscreen at 0x0; GPUI removes it).
      * -Attach -InvokeButton preview can be used to invoke 清理预览 on an already-running instance
        after selecting a row there.

    Exit codes: 0 = all assertions passed (or -InventoryOnly), 1 = assertion/enumeration failure.

.PARAMETER ExePath
    App executable. Default: dist\DashaoHuo-GPUI-win-x64\DashaoHuo.exe (relative paths resolve
    against the repo root). Ignored for launching when -Attach is used; with -Attach it narrows
    process matching by path.

.PARAMETER Attach
    Attach to an already-running instance instead of launching a new isolated one. Assumes the
    instance is on its idle main window; pass -NoInteraction if it is not.

.PARAMETER Baseline
    Use the pre-accessibility baseline expectations (only the search Edit, no Button controls).

.PARAMETER ExpectFile
    JSON expectations override (see .DESCRIPTION). Cannot be combined with -Baseline.

.PARAMETER OutDir
    Output directory for uia-<mode>.txt / uia-<mode>.json. Default: dist\verify\a11y.

.PARAMETER TimeoutSec
    Seconds to wait for the main window after launch/attach (default 90).

.PARAMETER SettleTimeoutSec
    Seconds to wait for the expected minimum number of descendants to appear (default 15).

.PARAMETER InteractionTimeoutSec
    Seconds to wait for each InvokePattern/click state change (default 10).

.PARAMETER InvokeButton
    AutomationId or Name of the button used for the InvokePattern smoke test (default: the
    interaction.button from expectations, which is preferences).

.PARAMETER NoInteraction
    Skip the InvokePattern smoke test.

.PARAMETER NoClickFallback
    Do not fall back to a mouse click if InvokePattern is unavailable or has no effect.

.PARAMETER InventoryOnly
    Only enumerate/print controls and write artifacts; do not assert; exit 0.

.PARAMETER KeepProcess
    Leave the launched app running after the probe (and keep its temp config dir) for inspection.

.PARAMETER MaxControls
    Safety cap on enumerated descendants (default 2000; truncation is reported).

.EXAMPLE
    pwsh -File rust-ui/verify/uia-probe.ps1 -Baseline -ExePath dist\DashaoHuo-GPUI-Parity-win-x64\DashaoHuo.exe

.EXAMPLE
    pwsh -File rust-ui/verify/uia-probe.ps1

.EXAMPLE
    pwsh -File rust-ui/verify/uia-probe.ps1 -Attach -InventoryOnly -NoInteraction
#>
[CmdletBinding()]
param(
    [string]$ExePath = '',
    [switch]$Attach,
    [switch]$Baseline,
    [string]$ExpectFile = '',
    [string]$OutDir = '',
    [int]$TimeoutSec = 90,
    [int]$SettleTimeoutSec = 15,
    [int]$InteractionTimeoutSec = 10,
    [string]$InvokeButton = '',
    [switch]$NoInteraction,
    [switch]$NoClickFallback,
    [switch]$InventoryOnly,
    [switch]$KeepProcess,
    [int]$MaxControls = 2000
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

$probeRoot = $PSScriptRoot
$repoRoot = [IO.Path]::GetFullPath((Join-Path $probeRoot '..\..'))
$target = 'x86_64-pc-windows-msvc'

function Resolve-FromRoot {
    param([string]$Path, [string]$Base)
    if ([string]::IsNullOrWhiteSpace($Path)) { return '' }
    if ([IO.Path]::IsPathRooted($Path)) { return [IO.Path]::GetFullPath($Path) }
    return [IO.Path]::GetFullPath((Join-Path $Base $Path))
}

function Get-HashValue {
    param($Hash, [string]$Key, $Default = $null)
    if ($null -ne $Hash -and $Hash -is [System.Collections.IDictionary] -and $Hash.ContainsKey($Key)) {
        return $Hash[$Key]
    }
    return $Default
}

function ConvertTo-Hashtable {
    param($InputObject)
    if ($null -eq $InputObject) { return $null }
    if ($InputObject -is [System.Collections.IDictionary]) {
        $h = @{}
        foreach ($k in @($InputObject.Keys)) { $h[$k] = ConvertTo-Hashtable $InputObject[$k] }
        return $h
    }
    if ($InputObject -is [System.Management.Automation.PSCustomObject]) {
        $h = @{}
        foreach ($p in $InputObject.PSObject.Properties) { $h[$p.Name] = ConvertTo-Hashtable $p.Value }
        return $h
    }
    if (($InputObject -is [System.Collections.IEnumerable]) -and ($InputObject -isnot [string])) {
        $list = @()
        foreach ($item in $InputObject) { $list += ,(ConvertTo-Hashtable $item) }
        return ,$list
    }
    return $InputObject
}

# --- expectations ---------------------------------------------------------------------------

$strictWindow = @{ name = '大扫货'; controlType = 'Window'; className = 'Zed::Window'; frameworkId = 'AccessKit'; minWidth = 1000; minHeight = 600 }

$defaultStrict = @{
    window = $strictWindow
    chromeFrameworkId = 'Win32'
    minDescendants = 10
    minButtons = 5
    minInvokableButtons = 5
    controls = @(
        @{ id = 'search'; name = '搜索当前目录'; controlType = 'Edit'; invoke = $null },
        @{ id = 'preferences'; name = '设置'; controlType = 'Button'; invoke = $true },
        @{ id = 'ai-panel'; name = 'AI 用途识别'; controlType = 'Button'; invoke = $true },
        @{ id = 'manage-keep'; name = '白名单'; controlType = 'Button'; invoke = $true },
        @{ id = 'scan-info'; name = '扫描信息'; controlType = 'Button'; invoke = $true },
        @{ id = 'action'; names = @('重新扫描', '停止'); controlType = 'Button'; invoke = $true },
        @{ id = 'back'; name = '返回'; controlType = 'Button'; invoke = $null },
        @{ id = 'preview'; name = '清理预览'; controlType = 'Button'; invoke = $false },
        @{ id = 'clear'; name = '取消选择'; controlType = 'Button'; invoke = $false }
    )
    interaction = @{ button = 'preferences'; expectControlId = 'close'; expectControlName = '关闭'; expectControlInvoke = $true }
}

$defaultBaseline = @{
    window = $strictWindow
    chromeFrameworkId = 'Win32'
    minDescendants = 1
    maxDescendants = 1
    maxButtons = 0
    controls = @(
        @{ name = '搜索当前目录'; controlType = 'Edit'; invoke = $false }
    )
    interaction = $null
}

if ($Baseline -and $ExpectFile -ne '') { throw 'Use either -Baseline or -ExpectFile, not both.' }

if ($ExpectFile -ne '') {
    $mode = 'custom'
    $expectPath = Resolve-FromRoot -Path $ExpectFile -Base $repoRoot
    if (!(Test-Path -LiteralPath $expectPath -PathType Leaf)) { throw "ExpectFile not found: $expectPath" }
    $rawExpect = Get-Content -LiteralPath $expectPath -Raw -Encoding UTF8 | ConvertFrom-Json
    $overrides = ConvertTo-Hashtable $rawExpect
    if ($null -eq $overrides -or $overrides -isnot [System.Collections.IDictionary]) { throw "ExpectFile must contain a JSON object: $expectPath" }
    $expect = @{}
    foreach ($k in $defaultStrict.Keys) { $expect[$k] = $defaultStrict[$k] }
    foreach ($k in $overrides.Keys) { $expect[$k] = $overrides[$k] }
    if ($expect.ContainsKey('window') -and $expect['window'] -isnot [System.Collections.IDictionary]) { throw "ExpectFile 'window' must be an object: $expectPath" }
    if ($expect.ContainsKey('controls') -and $null -eq $expect['controls']) { throw "ExpectFile 'controls' must be an array: $expectPath" }
} elseif ($Baseline) {
    $mode = 'baseline'
    $expect = $defaultBaseline
} else {
    $mode = 'strict'
    $expect = $defaultStrict
}

# --- reporting helpers ----------------------------------------------------------------------

$script:report = New-Object System.Collections.ArrayList
$script:checks = New-Object System.Collections.ArrayList

function Write-Log {
    param([string]$Text = '', [string]$Color = '')
    if ($Color -ne '') { Write-Host $Text -ForegroundColor $Color } else { Write-Host $Text }
    [void]$script:report.Add($Text)
}

function Add-Check {
    param([string]$Name, [bool]$Ok, [string]$Detail)
    [void]$script:checks.Add([pscustomobject][ordered]@{ name = $Name; ok = $Ok; detail = $Detail })
    if ($Ok) { Write-Log ("PASS  {0}  {1}" -f $Name, $Detail) 'Green' }
    else { Write-Log ("FAIL  {0}  {1}" -f $Name, $Detail) 'Red' }
}

# --- UIA helpers ----------------------------------------------------------------------------

function Test-UiaPattern {
    param($Element, $Pattern)
    $obj = $null
    try { return [bool]$Element.TryGetCurrentPattern($Pattern, [ref]$obj) } catch { return $false }
}

function Get-Snapshot {
    param([System.Windows.Automation.AutomationElement]$Window)
    $records = New-Object System.Collections.ArrayList
    $elements = New-Object System.Collections.ArrayList
    $skipped = 0
    $all = $Window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    $total = $all.Count
    foreach ($el in $all) {
        if ($records.Count -ge $MaxControls) { break }
        try {
            $cur = $el.Current
            $ct = ([string]$cur.ControlType.ProgrammaticName) -replace '^ControlType\.', ''
            $r = $cur.BoundingRectangle
            $rx = 0.0; $ry = 0.0; $rw = 0.0; $rh = 0.0
            if (-not $r.IsEmpty -and -not [double]::IsNaN($r.X) -and -not [double]::IsInfinity($r.X)) {
                $rx = [math]::Round($r.X); $ry = [math]::Round($r.Y); $rw = [math]::Round($r.Width); $rh = [math]::Round($r.Height)
            }
            $patterns = @()
            if (Test-UiaPattern -Element $el -Pattern ([System.Windows.Automation.InvokePattern]::Pattern)) { $patterns += 'Invoke' }
            if (Test-UiaPattern -Element $el -Pattern ([System.Windows.Automation.TogglePattern]::Pattern)) { $patterns += 'Toggle' }
            if (Test-UiaPattern -Element $el -Pattern ([System.Windows.Automation.SelectionItemPattern]::Pattern)) { $patterns += 'SelectionItem' }
            if (Test-UiaPattern -Element $el -Pattern ([System.Windows.Automation.ExpandCollapsePattern]::Pattern)) { $patterns += 'ExpandCollapse' }
            if (Test-UiaPattern -Element $el -Pattern ([System.Windows.Automation.ValuePattern]::Pattern)) { $patterns += 'Value' }
            $ak = ''
            try { $ak = [string]$cur.AcceleratorKey } catch { }
            $fw = [string]$cur.FrameworkId
            $isAppControl = ($chromeFw -eq '') -or ($fw -cne $chromeFw)
            $rec = [pscustomobject][ordered]@{
                index = $records.Count
                controlType = $ct
                name = [string]$cur.Name
                automationId = [string]$cur.AutomationId
                className = [string]$cur.ClassName
                frameworkId = $fw
                isApp = $isAppControl
                x = $rx; y = $ry; width = $rw; height = $rh
                rect = ("{0},{1} {2}x{3}" -f [int]$rx, [int]$ry, [int]$rw, [int]$rh)
                isEnabled = [bool]$cur.IsEnabled
                isOffscreen = [bool]$cur.IsOffscreen
                isKeyboardFocusable = [bool]$cur.IsKeyboardFocusable
                acceleratorKey = $ak
                invoke = ($patterns -contains 'Invoke')
                patterns = $patterns
            }
            [void]$records.Add($rec)
            [void]$elements.Add($el)
        } catch {
            $skipped++
        }
    }
    return @{ Records = @($records); Elements = @($elements); Total = $total; Truncated = ($total -gt $records.Count); Skipped = $skipped }
}

function Get-WindowInfo {
    param([System.Windows.Automation.AutomationElement]$Window)
    $cur = $Window.Current
    $r = $cur.BoundingRectangle
    $rx = 0.0; $ry = 0.0; $rw = 0.0; $rh = 0.0
    if (-not $r.IsEmpty -and -not [double]::IsNaN($r.X) -and -not [double]::IsInfinity($r.X)) {
        $rx = [math]::Round($r.X); $ry = [math]::Round($r.Y); $rw = [math]::Round($r.Width); $rh = [math]::Round($r.Height)
    }
    return [pscustomobject][ordered]@{
        name = [string]$cur.Name
        controlType = (([string]$cur.ControlType.ProgrammaticName) -replace '^ControlType\.', '')
        automationId = [string]$cur.AutomationId
        className = [string]$cur.ClassName
        frameworkId = [string]$cur.FrameworkId
        x = $rx; y = $ry; width = $rw; height = $rh
        rect = ("{0},{1} {2}x{3}" -f [int]$rx, [int]$ry, [int]$rw, [int]$rh)
        isEnabled = [bool]$cur.IsEnabled
        isOffscreen = [bool]$cur.IsOffscreen
        nativeWindowHandle = [int]$cur.NativeWindowHandle
    }
}

function Find-MainWindow {
    param([int]$ProcessId, [string]$TitleContains, [int]$MinWidth, [int]$MinHeight, [int]$TimeoutSec)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSec)
    $seen = '(no top-level window seen yet)'
    while ([DateTime]::UtcNow -lt $deadline) {
        $proc = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
        if ($null -eq $proc) { throw "App process $ProcessId exited before the main window appeared (startup window or crash)." }
        $wins = $null
        try {
            $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
            $wins = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $cond)
        } catch { }
        if ($null -ne $wins) {
            foreach ($w in $wins) {
                try {
                    $name = [string]$w.Current.Name
                    $type = ([string]$w.Current.ControlType.ProgrammaticName) -replace '^ControlType\.', ''
                    $r = $w.Current.BoundingRectangle
                    $wW = 0; $wH = 0
                    if (-not $r.IsEmpty -and -not [double]::IsNaN($r.Width)) { $wW = [int][math]::Round($r.Width); $wH = [int][math]::Round($r.Height) }
                    if ($type -eq 'Window' -and $name -like ("*" + $TitleContains + "*") -and $wW -ge $MinWidth -and $wH -ge $MinHeight) {
                        return $w
                    }
                    $seen = "window '$name' ($type) $($wW)x$($wH)"
                } catch { }
            }
        }
        Start-Sleep -Milliseconds 400
    }
    throw "Timed out after $($TimeoutSec)s waiting for the MAIN window (title like '*$TitleContains*', >= $($MinWidth)x$($MinHeight); the startup window is 428x170 and is ignored). Last seen: $seen"
}

function Wait-ForControl {
    param($Window, [string]$Id, [string]$Name, [int]$TimeoutSec)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSec)
    while ($true) {
        $s = $null
        try { $s = Get-Snapshot -Window $Window } catch { $s = $null }
        if ($null -ne $s) {
            foreach ($r in $s.Records) {
                if (-not $r.isApp) { continue }
                if (-not ($r.automationId -ceq $Id)) { continue }
                if ($Name -ne '' -and -not ($r.name -ceq $Name)) { continue }
                # "Appeared" means visible: WPF can keep a collapsed peer in the tree offscreen at 0x0; GPUI removes the node instead.
                if ($r.isOffscreen -or $r.width -le 0 -or $r.height -le 0) { continue }
                return $r
            }
        }
        if ([DateTime]::UtcNow -ge $deadline) { return $null }
        Start-Sleep -Milliseconds 250
    }
}

function Wait-ForControlGone {
    param($Window, [string]$Id, [string]$Name, [int]$TimeoutSec)
    $deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSec)
    while ($true) {
        $s = $null
        try { $s = Get-Snapshot -Window $Window } catch { $s = $null }
        $still = $false
        if ($null -ne $s) {
            foreach ($r in $s.Records) {
                if (-not $r.isApp) { continue }
                if (-not ($r.automationId -ceq $Id)) { continue }
                if ($Name -ne '' -and -not ($r.name -ceq $Name)) { continue }
                # Offscreen / zero-size means collapsed or hidden, not gone from the tree.
                if ($r.isOffscreen -or $r.width -le 0 -or $r.height -le 0) { continue }
                $still = $true; break
            }
        }
        if (-not $still) { return $true }
        if ([DateTime]::UtcNow -ge $deadline) { return $false }
        Start-Sleep -Milliseconds 250
    }
}

function Ensure-MouseType {
    if (-not ('DshUiaMouse' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class DshUiaMouse {
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, UIntPtr dwExtraInfo);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
    }
}

function Send-ClickAt {
    param([int]$Hwnd, [double]$X, [double]$Y)
    Ensure-MouseType
    if ($Hwnd -ne 0) {
        [void][DshUiaMouse]::ShowWindow([IntPtr]$Hwnd, 9)
        [void][DshUiaMouse]::SetForegroundWindow([IntPtr]$Hwnd)
        Start-Sleep -Milliseconds 300
    }
    $px = [int][math]::Round($X); $py = [int][math]::Round($Y)
    if (-not [DshUiaMouse]::SetCursorPos($px, $py)) { throw "SetCursorPos($px,$py) failed" }
    Start-Sleep -Milliseconds 80
    [DshUiaMouse]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 50
    [DshUiaMouse]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 150
}

function Invoke-AndWaitAppear {
    param($Window, $Element, $Record, [int]$Hwnd, [bool]$AllowClickFallback, [string]$ExpectId, [string]$ExpectName, [int]$WaitSec)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $notes = @()
    $invokeObj = $null
    $hasInvoke = $false
    try { $hasInvoke = [bool]$Element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invokeObj) } catch { }
    if ($hasInvoke) {
        try {
            $invokeObj.Invoke()
            $found = Wait-ForControl -Window $Window -Id $ExpectId -Name $ExpectName -TimeoutSec $WaitSec
            if ($null -ne $found) {
                $clock.Stop()
                return @{ Ok = $true; Method = 'InvokePattern'; Found = $found; Notes = $notes; ElapsedSec = [math]::Round($clock.Elapsed.TotalSeconds, 2); Error = '' }
            }
            $notes += 'InvokePattern.Invoke did not make the drawer control appear'
        } catch {
            $notes += ('InvokePattern.Invoke threw: ' + $_.Exception.Message)
        }
    } else {
        $notes += 'InvokePattern not supported on the trigger'
    }
    if ($AllowClickFallback) {
        try {
            Send-ClickAt -Hwnd $Hwnd -X ($Record.x + ($Record.width / 2.0)) -Y ($Record.y + ($Record.height / 2.0))
            $found = Wait-ForControl -Window $Window -Id $ExpectId -Name $ExpectName -TimeoutSec $WaitSec
            if ($null -ne $found) {
                $clock.Stop()
                return @{ Ok = $true; Method = 'click'; Found = $found; Notes = $notes; ElapsedSec = [math]::Round($clock.Elapsed.TotalSeconds, 2); Error = '' }
            }
            $notes += 'mouse click did not make the drawer control appear'
        } catch {
            $notes += ('mouse click failed: ' + $_.Exception.Message)
        }
    } else {
        $notes += 'click fallback disabled (-NoClickFallback)'
    }
    $clock.Stop()
    return @{ Ok = $false; Method = 'none'; Found = $null; Notes = $notes; ElapsedSec = [math]::Round($clock.Elapsed.TotalSeconds, 2); Error = ($notes -join '; ') }
}

function Invoke-AndWaitDisappear {
    param($Window, $Element, $Record, [int]$Hwnd, [bool]$AllowClickFallback, [string]$Id, [string]$Name, [int]$WaitSec)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $notes = @()
    $invokeObj = $null
    $hasInvoke = $false
    try { $hasInvoke = [bool]$Element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invokeObj) } catch { }
    if ($hasInvoke) {
        try {
            $invokeObj.Invoke()
            if (Wait-ForControlGone -Window $Window -Id $Id -Name $Name -TimeoutSec $WaitSec) {
                $clock.Stop()
                return @{ Ok = $true; Method = 'InvokePattern'; Notes = $notes; ElapsedSec = [math]::Round($clock.Elapsed.TotalSeconds, 2); Error = '' }
            }
            $notes += 'InvokePattern.Invoke did not close the drawer'
        } catch {
            $notes += ('InvokePattern.Invoke threw: ' + $_.Exception.Message)
        }
    } else {
        $notes += 'InvokePattern not supported on the close control'
    }
    if ($AllowClickFallback) {
        try {
            Send-ClickAt -Hwnd $Hwnd -X ($Record.x + ($Record.width / 2.0)) -Y ($Record.y + ($Record.height / 2.0))
            if (Wait-ForControlGone -Window $Window -Id $Id -Name $Name -TimeoutSec $WaitSec) {
                $clock.Stop()
                return @{ Ok = $true; Method = 'click'; Notes = $notes; ElapsedSec = [math]::Round($clock.Elapsed.TotalSeconds, 2); Error = '' }
            }
            $notes += 'mouse click did not close the drawer'
        } catch {
            $notes += ('mouse click failed: ' + $_.Exception.Message)
        }
    } else {
        $notes += 'click fallback disabled (-NoClickFallback)'
    }
    $clock.Stop()
    return @{ Ok = $false; Method = 'none'; Notes = $notes; ElapsedSec = [math]::Round($clock.Elapsed.TotalSeconds, 2); Error = ($notes -join '; ') }
}

# --- expectation assertions -----------------------------------------------------------------

function Test-ExpectedControls {
    param($Controls, $Expect)
    $appControls = @($Controls | Where-Object { $_.isApp })
    foreach ($exp in @($Expect.controls)) {
        $id = ''
        if ($exp.ContainsKey('id') -and $null -ne $exp['id']) { $id = [string]$exp['id'] }
        $names = @()
        if ($exp.ContainsKey('name') -and $null -ne $exp['name'] -and [string]$exp['name'] -ne '') { $names += [string]$exp['name'] }
        if ($exp.ContainsKey('names') -and $null -ne $exp['names']) { foreach ($n in @($exp['names'])) { $names += [string]$n } }
        $ct = ''
        if ($exp.ContainsKey('controlType') -and $null -ne $exp['controlType']) { $ct = [string]$exp['controlType'] }
        $invokeExpect = $null
        if ($exp.ContainsKey('invoke') -and $null -ne $exp['invoke']) { $invokeExpect = [bool]$exp['invoke'] }
        $label = if ($id -ne '') { $id } elseif ($names.Count -gt 0) { $names[0] } else { '(unnamed)' }
        if ($id -eq '' -and $names.Count -eq 0) {
            Add-Check ("control " + $label) $false 'expectation has neither id nor name'
            continue
        }
        $problems = @()
        $rec = $null
        if ($id -ne '') {
            $byId = @($appControls | Where-Object { $_.automationId -ceq $id })
            if ($byId.Count -eq 0) {
                $problems += "no control with AutomationId '$id'"
            } elseif ($names.Count -gt 0) {
                $byName = @($byId | Where-Object { $names -ccontains $_.name })
                if ($byName.Count -gt 0) { $rec = $byName[0] }
                else {
                    $rec = $byId[0]
                    $problems += ("Name mismatch: expected '{0}', got '{1}'" -f ($names -join "' or '"), $rec.name)
                }
            } else {
                $rec = $byId[0]
            }
        } else {
            $cands = @($appControls | Where-Object { $names -ccontains $_.name })
            if ($cands.Count -eq 0) {
                $problems += ("no control with Name '{0}'" -f ($names -join "' or '"))
            } elseif ($ct -ne '') {
                $byType = @($cands | Where-Object { $_.controlType -ceq $ct })
                if ($byType.Count -gt 0) { $rec = $byType[0] }
                else {
                    $rec = $cands[0]
                    $problems += ("ControlType mismatch: expected '{0}', got '{1}'" -f $ct, $rec.controlType)
                }
            } else {
                $rec = $cands[0]
            }
        }
        if ($null -ne $rec) {
            if ($ct -ne '' -and $rec.controlType -cne $ct) { $problems += ("ControlType mismatch: expected '{0}', got '{1}'" -f $ct, $rec.controlType) }
            if ($null -ne $invokeExpect) {
                if ([bool]$rec.invoke -ne $invokeExpect) { $problems += ("InvokePattern expected {0}, got {1}" -f $invokeExpect, [bool]$rec.invoke) }
            }
        }
        $desc = if ($null -ne $rec) { ("{0} '{1}' id='{2}' invoke={3}" -f $rec.controlType, $rec.name, $rec.automationId, $rec.invoke) } else { 'not found' }
        if ($problems.Count -eq 0) { Add-Check ("control " + $label) $true $desc }
        else { Add-Check ("control " + $label) $false ($desc + ' :: ' + ($problems -join '; ')) }
    }
}

# --- main -----------------------------------------------------------------------------------

$localExeDefault = Join-Path $repoRoot 'dist\DashaoHuo-GPUI-win-x64\DashaoHuo.exe'
$exeResolved = if ($ExePath -ne '') { Resolve-FromRoot -Path $ExePath -Base $repoRoot } else { $localExeDefault }
$outRoot = if ([string]::IsNullOrWhiteSpace($OutDir)) { Join-Path $repoRoot 'dist\verify\a11y' } else { Resolve-FromRoot -Path $OutDir -Base $repoRoot }
New-Item -ItemType Directory -Path $outRoot -Force | Out-Null
$txtPath = Join-Path $outRoot ("uia-$mode.txt")
$jsonPath = Join-Path $outRoot ("uia-$mode.json")
$chromeFw = [string](Get-HashValue $expect 'chromeFrameworkId' 'Win32')

$launchArgs = @('--sample', '100k', '--no-elevate')
$startedAt = Get-Date
$clock = [Diagnostics.Stopwatch]::StartNew()
$launchedProc = $null
$launched = $false
$tempConfig = ''
$keepTempConfig = $false
$attached = [bool]$Attach
$exeForReport = if ($Attach -and $ExePath -eq '') { '' } else { $exeResolved }
$configDirForReport = ''
$windowEl = $null
$windowInfo = $null
$snap = $null
$controls = @()
$appCount = 0
$chromeCount = 0
$hwnd = 0
$fatal = ''
$interactionResult = [ordered]@{ skipped = $true; reason = ''; trigger = ''; openMethod = ''; openOk = $false; closeMethod = ''; closeOk = $false; expectedControlId = ''; expectedControlName = ''; notes = @() }

Write-Log '== rust-ui UIA probe =='
Write-Log ("mode:        {0}" -f $mode)
Write-Log ("started:     {0}" -f $startedAt.ToString('yyyy-MM-dd HH:mm:ss'))
Write-Log ("repo:        {0}" -f $repoRoot)
Write-Log ("exe:         {0}" -f $(if ($exeForReport -ne '') { $exeForReport } else { '(existing process)' }))

if (-not $NoClickFallback) {
    try {
        Ensure-MouseType
        [void][DshUiaMouse]::SetProcessDPIAware()
    } catch {
        Write-Log ("note: DPI/mouse initialization failed (click fallback may be inaccurate): {0}" -f $_.Exception.Message) 'Yellow'
    }
}

try {
    $procId = 0
    if ($Attach) {
        $procName = if ($ExePath -ne '') { [IO.Path]::GetFileNameWithoutExtension($exeResolved) } else { 'DashaoHuo' }
        $cands = @(Get-Process -Name $procName -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 })
        if ($ExePath -ne '') {
            $cands = @($cands | Where-Object { try { $_.Path -ieq $exeResolved } catch { $false } })
        }
        if ($cands.Count -eq 0) {
            throw "No running '$procName' process with a window found for -Attach. Start the app first or omit -Attach so the probe launches its own isolated instance."
        }
        if ($cands.Count -gt 1) { Write-Log ("note: {0} candidate '{1}' processes; attaching to PID {2}" -f $cands.Count, $procName, $cands[0].Id) }
        $procId = [int]$cands[0].Id
        $configDirForReport = [string]$env:DASHAOHUO_CONFIG_DIR
        Write-Log ("attached:    PID {0} (no launch; existing instance is not modified or closed)" -f $procId)
    } else {
        if (!(Test-Path -LiteralPath $exeResolved -PathType Leaf)) {
            throw "ExePath not found: $exeResolved. Build/package the app first, pass -ExePath, or use -Attach."
        }
        $tempConfig = Join-Path ([IO.Path]::GetTempPath()) ('dashao-uia-' + [guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $tempConfig -Force | Out-Null
        $configDirForReport = $tempConfig
        $oldCfg = $env:DASHAOHUO_CONFIG_DIR
        $env:DASHAOHUO_CONFIG_DIR = $tempConfig
        try {
            $exeDir = Split-Path -Parent $exeResolved
            $launchedProc = Start-Process -FilePath $exeResolved -ArgumentList $launchArgs -WorkingDirectory $exeDir -PassThru
            $launched = $true
        } finally {
            $env:DASHAOHUO_CONFIG_DIR = $oldCfg
        }
        $procId = [int]$launchedProc.Id
        Write-Log ("launched:    PID {0}" -f $procId)
        Write-Log ("launch args: {0}" -f ($launchArgs -join ' '))
        Write-Log ("config dir:  {0} (temp, isolated)" -f $tempConfig)
        Write-Log "note: waiting for the MAIN window (1040x640+); the 428x170 startup window is ignored."
    }

    $winExpForFind = Get-HashValue $expect 'window' $strictWindow
    $findTitle = [string](Get-HashValue $winExpForFind 'name' '大扫货')
    $findMinW = [int](Get-HashValue $winExpForFind 'minWidth' 1000)
    $findMinH = [int](Get-HashValue $winExpForFind 'minHeight' 600)
    $windowEl = Find-MainWindow -ProcessId $procId -TitleContains $findTitle -MinWidth $findMinW -MinHeight $findMinH -TimeoutSec $TimeoutSec
    $windowInfo = Get-WindowInfo -Window $windowEl
    try { $hwnd = [int]$windowInfo.nativeWindowHandle } catch { $hwnd = 0 }

    Write-Log ("window:      name='{0}' | ControlType={1} | class='{2}' | framework='{3}' | rect={4} | enabled={5}" -f $windowInfo.name, $windowInfo.controlType, $windowInfo.className, $windowInfo.frameworkId, $windowInfo.rect, $windowInfo.isEnabled)
    Write-Log "note: startup window is 428x170; this is the main window (rect width/height checked below)."

    $waitMin = if ($InventoryOnly) { 1 } else { [int](Get-HashValue $expect 'minDescendants' 1) }
    $deadline = [DateTime]::UtcNow.AddSeconds($SettleTimeoutSec)
    $lastTotal = -1
    $stablePolls = 0
    $snap = Get-Snapshot -Window $windowEl
    while ($true) {
        $appNow = @($snap.Records | Where-Object { $_.isApp }).Count
        if ($appNow -ge $waitMin) { break }
        if ($appNow -eq $lastTotal -and $appNow -gt 0) { $stablePolls++ } else { $stablePolls = 0 }
        $lastTotal = $appNow
        if ($stablePolls -ge 5) { break }
        if ([DateTime]::UtcNow -ge $deadline) { break }
        Start-Sleep -Milliseconds 300
        $snap = Get-Snapshot -Window $windowEl
    }
    Start-Sleep -Milliseconds 500
    $snap = Get-Snapshot -Window $windowEl
    $controls = @($snap.Records)
    $total = $snap.Total
    $appControls = @($controls | Where-Object { $_.isApp })
    $chromeControls = @($controls | Where-Object { -not $_.isApp })
    $appCount = $appControls.Count
    $chromeCount = $chromeControls.Count

    $truncNote = ''
    if ($snap.Truncated) { $truncNote = (", showing first {0}" -f $controls.Count) }
    $chromeText = if ($chromeFw -ne '') { "'" + $chromeFw + "'" } else { 'none' }
    Write-Log ''
    Write-Log ("== controls ({0} UIA descendant(s){1}; app={2}, chrome={3} (FrameworkId {4}); {5} stale/skipped) ==" -f $total, $truncNote, $appCount, $chromeCount, $chromeText, $snap.Skipped)
    Write-Log ("{0,-5} {1,-15} {2,-34} {3,-24} {4,-22} {5,-22} {6,-8} {7,-8} {8,-8} {9,-7} {10,-6} {11}" -f '#', 'ControlType', 'Name', 'AutomationId', 'ClassName', 'Rect', 'Enabled', 'Offscr', 'Focus', 'Invoke', 'App', 'Patterns')
    foreach ($c in $controls) {
        Write-Log ("{0,-5} {1,-15} {2,-34} {3,-24} {4,-22} {5,-22} {6,-8} {7,-8} {8,-8} {9,-7} {10,-6} {11}" -f $c.index, $c.controlType, ("'" + $c.name + "'"), ("'" + $c.automationId + "'"), ("'" + $c.className + "'"), $c.rect, $c.isEnabled, $c.isOffscreen, $c.isKeyboardFocusable, $c.invoke, $c.isApp, ($c.patterns -join ','))
    }
    $roleHist = (($appControls | Group-Object controlType | Sort-Object Count -Descending | ForEach-Object { "{0}={1}" -f $_.Name, $_.Count }) -join ', ')
    if ($roleHist -eq '') { $roleHist = '(none)' }
    Write-Log ("roles (app controls only): {0}" -f $roleHist)
    if ($chromeCount -gt 0) { Write-Log ("note: {0} window-chrome node(s) with FrameworkId '{1}' are listed above as App=False and excluded from app counts, expected-control matching and InvokePattern lookups." -f $chromeCount, $chromeFw) }

    if ($InventoryOnly) {
        $interactionResult.skipped = $true
        $interactionResult.reason = 'InventoryOnly'
        Write-Log ''
        Write-Log 'inventory-only: no assertions evaluated'
    } else {
        Write-Log ''
        Write-Log '-- checks --'

        # Window identity.
        $winExp = Get-HashValue $expect 'window' @{}
        $winProblems = @()
        $expWinName = [string](Get-HashValue $winExp 'name' '')
        if ($expWinName -ne '' -and $windowInfo.name -notlike ("*" + $expWinName + "*")) { $winProblems += ("Name expected '*{0}*', got '{1}'" -f $expWinName, $windowInfo.name) }
        $expWinType = [string](Get-HashValue $winExp 'controlType' '')
        if ($expWinType -ne '' -and $windowInfo.controlType -ne $expWinType) { $winProblems += ("ControlType expected '{0}', got '{1}'" -f $expWinType, $windowInfo.controlType) }
        $expWinClass = [string](Get-HashValue $winExp 'className' '')
        if ($expWinClass -ne '' -and $windowInfo.className -ne $expWinClass) { $winProblems += ("ClassName expected '{0}', got '{1}'" -f $expWinClass, $windowInfo.className) }
        $expWinFw = [string](Get-HashValue $winExp 'frameworkId' '')
        if ($expWinFw -ne '' -and $windowInfo.frameworkId -ne $expWinFw) { $winProblems += ("FrameworkId expected '{0}', got '{1}'" -f $expWinFw, $windowInfo.frameworkId) }
        $winDesc = ("{0} '{1}' | class='{2}' | framework='{3}' | rect={4}" -f $windowInfo.controlType, $windowInfo.name, $windowInfo.className, $windowInfo.frameworkId, $windowInfo.rect)
        if ($winProblems.Count -eq 0) { Add-Check 'window' $true $winDesc } else { Add-Check 'window' $false ($winDesc + ' :: ' + ($winProblems -join '; ')) }

        # Main window size (startup window 428x170 vs main 1040x640+).
        $minW = [int](Get-HashValue $winExp 'minWidth' 0)
        $minH = [int](Get-HashValue $winExp 'minHeight' 0)
        if ($minW -gt 0 -or $minH -gt 0) {
            $sizeOk = ($windowInfo.width -ge $minW) -and ($windowInfo.height -ge $minH)
            Add-Check 'window-size' $sizeOk ("main window rect {0}x{1} (expected >= {2}x{3}; startup window 428x170 must not be used)" -f $windowInfo.width, $windowInfo.height, $minW, $minH)
        }

        # Descendant count.
        $minDesc = [int](Get-HashValue $expect 'minDescendants' 0)
        $maxDesc = Get-HashValue $expect 'maxDescendants' $null
        $descProblems = @()
        if ($appCount -lt $minDesc) { $descProblems += ("expected at least {0} app controls, got {1}" -f $minDesc, $appCount) }
        if ($null -ne $maxDesc -and $appCount -gt [int]$maxDesc) { $descProblems += ("expected at most {0} app controls, got {1}" -f [int]$maxDesc, $appCount) }
        $maxDescText = if ($null -eq $maxDesc) { 'none' } else { [string][int]$maxDesc }
        $descDetail = ("app controls: {0} (min {1}, max {2}; pre-a11y baseline = 1) | raw UIA descendants: {3} ({4} window chrome excluded){5}" -f $appCount, $minDesc, $maxDescText, $total, $chromeCount, $(if ($descProblems.Count -gt 0) { ' :: ' + ($descProblems -join '; ') } else { '' }))
        Add-Check 'descendants' ($descProblems.Count -eq 0) $descDetail

        # Button inventory.
        $namedButtons = @($appControls | Where-Object { $_.controlType -ceq 'Button' -and -not [string]::IsNullOrWhiteSpace($_.name) })
        $invokableNamedButtons = @($namedButtons | Where-Object { $_.invoke })
        $minButtons = [int](Get-HashValue $expect 'minButtons' 0)
        $minInvokable = [int](Get-HashValue $expect 'minInvokableButtons' 0)
        $maxButtons = Get-HashValue $expect 'maxButtons' $null
        $btnProblems = @()
        if ($namedButtons.Count -lt $minButtons) { $btnProblems += ("expected at least {0} named Button controls, got {1}" -f $minButtons, $namedButtons.Count) }
        if ($invokableNamedButtons.Count -lt $minInvokable) { $btnProblems += ("expected at least {0} invokable named Button controls, got {1}" -f $minInvokable, $invokableNamedButtons.Count) }
        if ($null -ne $maxButtons -and $namedButtons.Count -gt [int]$maxButtons) { $btnProblems += ("expected at most {0} named Button controls, got {1}" -f [int]$maxButtons, $namedButtons.Count) }
        $maxButtonsText = if ($null -eq $maxButtons) { '' } else { (", max {0}" -f [int]$maxButtons) }
        $btnDetail = ("named app Button controls: {0} (min {1}{2}); invokable named: {3} (min {4}); roles (app only): {5}" -f $namedButtons.Count, $minButtons, $maxButtonsText, $invokableNamedButtons.Count, $minInvokable, $roleHist)
        if ($btnProblems.Count -gt 0) { $btnDetail += (' :: ' + ($btnProblems -join '; ')) }
        Add-Check 'button-count' ($btnProblems.Count -eq 0) $btnDetail

        # Planned named controls.
        Test-ExpectedControls -Controls $appControls -Expect $expect

        # InvokePattern / click smoke test on one named Button.
        $interactionExp = Get-HashValue $expect 'interaction' $null
        if ($NoInteraction) {
            $interactionResult.reason = '-NoInteraction'
        } elseif ($null -eq $interactionExp) {
            $interactionResult.reason = 'no interaction expected for this mode'
        } else {
            $interactionResult.skipped = $false
            $triggerKey = if ($InvokeButton -ne '') { $InvokeButton } else { [string](Get-HashValue $interactionExp 'button' 'preferences') }
            $expId = [string](Get-HashValue $interactionExp 'expectControlId' 'close')
            $expName = [string](Get-HashValue $interactionExp 'expectControlName' '关闭')
            $expInvoke = [bool](Get-HashValue $interactionExp 'expectControlInvoke' $true)
            $interactionResult.trigger = $triggerKey
            $interactionResult.expectedControlId = $expId
            $interactionResult.expectedControlName = $expName
            $triggerIdx = -1
            for ($k = 0; $k -lt $controls.Count; $k++) {
                $c = $controls[$k]
                if ($c.isApp -and -not $c.isOffscreen -and $c.width -gt 0 -and $c.height -gt 0 -and (($c.automationId -ceq $triggerKey) -or ($c.name -ceq $triggerKey))) { $triggerIdx = $k; break }
            }
            if ($triggerIdx -lt 0) {
                Add-Check 'interaction-open' $false ("trigger button '{0}' not found in the idle snapshot; cannot smoke-test InvokePattern" -f $triggerKey)
                Add-Check 'interaction-close' $false 'skipped: the panel did not open'
                $interactionResult.notes = @("trigger '$triggerKey' not found")
            } else {
                $triggerRec = $controls[$triggerIdx]
                $triggerEl = $snap.Elements[$triggerIdx]
                $openRes = Invoke-AndWaitAppear -Window $windowEl -Element $triggerEl -Record $triggerRec -Hwnd $hwnd -AllowClickFallback ([bool](-not $NoClickFallback)) -ExpectId $expId -ExpectName $expName -WaitSec $InteractionTimeoutSec
                $interactionResult.openMethod = $openRes.Method
                $openOk = [bool]$openRes.Ok
                $openProblems = @()
                if ($openOk -and $expInvoke -and -not $openRes.Found.invoke) {
                    $openProblems += ("expected control '{0}' ({1}) does not support InvokePattern" -f $expId, $openRes.Found.controlType)
                    $openOk = $false
                }
                $openTrigger = ("{0} '{1}' (invoke={2}, id='{3}')" -f $triggerRec.controlType, $triggerRec.name, $triggerRec.invoke, $triggerRec.automationId)
                if ($openOk) {
                    $openDetail = ("{0} via {1} -> drawer opened: {2} '{3}' id='{4}' invoke={5} in {6}s" -f $openTrigger, $openRes.Method, $openRes.Found.controlType, $openRes.Found.name, $openRes.Found.automationId, $openRes.Found.invoke, $openRes.ElapsedSec)
                    if (@($openRes.Notes).Count -gt 0) { $openDetail += (' [fallback: ' + (@($openRes.Notes) -join '; ') + ']') }
                    Add-Check 'interaction-open' $true $openDetail
                } else {
                    $openDetail = ("{0} via {1} did not open the panel in {2}s" -f $openTrigger, $openRes.Method, $openRes.ElapsedSec)
                    if ($openProblems.Count -gt 0) { $openDetail += (' :: ' + ($openProblems -join '; ')) }
                    if (@($openRes.Notes).Count -gt 0) { $openDetail += (' :: ' + (@($openRes.Notes) -join '; ')) }
                    Add-Check 'interaction-open' $false $openDetail
                }
                $interactionResult.openOk = $openOk
                $interactionResult.notes = @($openRes.Notes)
                if ($openOk) {
                    $panelSnap = Get-Snapshot -Window $windowEl
                    $closeIdx = -1
                    for ($k = 0; $k -lt $panelSnap.Records.Count; $k++) {
                        $c = $panelSnap.Records[$k]
                        if ($c.isApp -and -not $c.isOffscreen -and $c.width -gt 0 -and $c.height -gt 0 -and ($c.automationId -ceq $expId) -and ($expName -eq '' -or ($c.name -ceq $expName))) { $closeIdx = $k; break }
                    }
                    if ($closeIdx -lt 0) {
                        Add-Check 'interaction-close' $false ("control id='{0}' name='{1}' vanished before it could be invoked" -f $expId, $expName)
                    } else {
                        $closeRec = $panelSnap.Records[$closeIdx]
                        $closeEl = $panelSnap.Elements[$closeIdx]
                        $closeRes = Invoke-AndWaitDisappear -Window $windowEl -Element $closeEl -Record $closeRec -Hwnd $hwnd -AllowClickFallback ([bool](-not $NoClickFallback)) -Id $expId -Name $expName -WaitSec $InteractionTimeoutSec
                        $interactionResult.closeMethod = $closeRes.Method
                        $interactionResult.closeOk = [bool]$closeRes.Ok
                        $closeTrigger = ("{0} '{1}' (id='{2}', invoke={3})" -f $closeRec.controlType, $closeRec.name, $closeRec.automationId, $closeRec.invoke)
                        if ($closeRes.Ok) {
                            $closeDetail = ("{0} via {1} -> drawer closed in {2}s" -f $closeTrigger, $closeRes.Method, $closeRes.ElapsedSec)
                            if (@($closeRes.Notes).Count -gt 0) { $closeDetail += (' [fallback: ' + (@($closeRes.Notes) -join '; ') + ']') }
                            Add-Check 'interaction-close' $true $closeDetail
                        } else {
                            $closeDetail = ("{0} via {1} did not close the drawer in {2}s :: {3}" -f $closeTrigger, $closeRes.Method, $closeRes.ElapsedSec, (@($closeRes.Notes) -join '; '))
                            Add-Check 'interaction-close' $false $closeDetail
                        }
                    }
                } else {
                    Add-Check 'interaction-close' $false 'skipped: the panel did not open, so close could not be exercised'
                }
            }
        }
    }
} catch {
    $fatal = ($_.Exception.Message -replace '\r?\n', ' | ')
    Write-Log ''
    Write-Log ("ERROR " + $fatal) 'Red'
} finally {
    if ($launched -and $null -ne $launchedProc) {
        try {
            $p = Get-Process -Id $launchedProc.Id -ErrorAction SilentlyContinue
            if ($null -ne $p -and -not $p.HasExited) {
                if ($KeepProcess) {
                    $keepTempConfig = $true
                    Write-Log ("note: leaving app PID {0} running (-KeepProcess); temp config: {1}" -f $launchedProc.Id, $tempConfig)
                } else {
                    try { [void]$p.CloseMainWindow() } catch { }
                    $exited = $false
                    try { $exited = $p.WaitForExit(4000) } catch { $exited = $false }
                    if (-not $exited) {
                        try { $p.Kill() } catch { }
                        try { [void]$p.WaitForExit(3000) } catch { }
                    }
                }
            }
        } catch {
            Write-Log ("warning: failed to close the launched app cleanly: {0}" -f $_.Exception.Message) 'Yellow'
        }
    }
    if ($tempConfig -ne '' -and -not $keepTempConfig) {
        try {
            $tempBase = [IO.Path]::GetTempPath()
            $resolvedTemp = [IO.Path]::GetFullPath($tempConfig)
            if ($resolvedTemp.StartsWith($tempBase, [StringComparison]::OrdinalIgnoreCase) -and (Test-Path -LiteralPath $resolvedTemp)) {
                Remove-Item -LiteralPath $resolvedTemp -Recurse -Force -ErrorAction SilentlyContinue
            }
        } catch { }
    }
}

$clock.Stop()

$checksArray = @($script:checks)
$failures = @($checksArray | Where-Object { -not $_.ok } | ForEach-Object { "{0}: {1}" -f $_.name, $_.detail })
$passedFlag = ($fatal -eq '') -and ($failures.Count -eq 0)

Write-Log ''
if ($fatal -ne '') {
    Write-Log ("RESULT: ERROR - {0}" -f $fatal) 'Red'
} elseif ($InventoryOnly) {
    Write-Log ("RESULT: INVENTORY ONLY ({0} control(s) listed; 0 checks)" -f $controls.Count) 'Green'
} elseif ($passedFlag) {
    Write-Log ("RESULT: PASS ({0} check(s))" -f $checksArray.Count) 'Green'
} else {
    Write-Log ("RESULT: FAIL ({0} of {1} check(s) failed)" -f $failures.Count, $checksArray.Count) 'Red'
}
Write-Log ("report: {0}" -f $txtPath)
Write-Log ("json:   {0}" -f $jsonPath)

$result = [pscustomobject][ordered]@{
    schema = 'dashao-uia-probe/1'
    mode = $mode
    inventoryOnly = [bool]$InventoryOnly
    startedAt = $startedAt.ToString('yyyy-MM-ddTHH:mm:ssK')
    durationSec = [math]::Round($clock.Elapsed.TotalSeconds, 2)
    exePath = $exeForReport
    attached = $attached
    launchArgs = $launchArgs
    configDir = $configDirForReport
    window = $windowInfo
    chromeFrameworkId = $chromeFw
    descendantCount = if ($null -ne $snap) { $snap.Total } else { 0 }
    appControlCount = $appCount
    chromeControlCount = $chromeCount
    enumeratedCount = $controls.Count
    truncated = if ($null -ne $snap) { [bool]$snap.Truncated } else { $false }
    controls = $controls
    checks = $checksArray
    failures = $failures
    interaction = $interactionResult
    fatal = $fatal
    passed = $passedFlag
    exitCode = if ($passedFlag) { 0 } else { 1 }
    artifacts = [ordered]@{ text = $txtPath; json = $jsonPath }
}

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$writeError = ''
try {
    [IO.File]::WriteAllText($txtPath, (($script:report -join [Environment]::NewLine) + [Environment]::NewLine), $utf8NoBom)
    $json = $result | ConvertTo-Json -Depth 10
    [IO.File]::WriteAllText($jsonPath, ($json + [Environment]::NewLine), $utf8NoBom)
} catch {
    $writeError = $_.Exception.Message
    Write-Host ("ERROR writing artifacts: {0}" -f $writeError) -ForegroundColor Red
}

if ($writeError -ne '') { exit 1 }
if ($passedFlag) { exit 0 }
exit 1
