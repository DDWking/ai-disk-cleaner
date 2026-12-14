param([Parameter(Mandatory)][ValidateSet('StartupCheck','UiRegressionCheck','CleanupPresentationCheck')]$Scenario,
    [string]$Executable, [switch]$LegacySettings)
$ErrorActionPreference = 'Stop'
$desktopStartup = $Scenario -eq 'StartupCheck'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (!$Executable) {
    $Executable = Join-Path $repo 'src\AiDiskCleaner\bin\Release\net8.0-windows10.0.19041.0\win-x64\AiDiskCleaner.exe'
}
if (!(Test-Path -LiteralPath $Executable)) { throw 'Build AiDiskCleaner.sln -c Release before running the WinUI checks.' }
$Executable = (Resolve-Path -LiteralPath $Executable).Path
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$hostLabel = 'elevated app'
if (!$admin) {
    # Only the separate test build may run UI automation without an administrator token.
    $releaseExe = $Executable
    $hostLabel = 'SmokeTest host'
    $Executable = Join-Path $repo 'src\AiDiskCleaner\bin\SmokeTest\net8.0-windows10.0.19041.0\win-x64\AiDiskCleaner.exe'
    $smokeDll = [IO.Path]::ChangeExtension($Executable,'dll')
    $releaseDll = [IO.Path]::ChangeExtension($releaseExe,'dll')
    if ($desktopStartup -or !(Test-Path -LiteralPath $Executable) -or !(Test-Path -LiteralPath $smokeDll) -or
            (Get-Item -LiteralPath $smokeDll).LastWriteTimeUtc -lt (Get-Item -LiteralPath $releaseDll).LastWriteTimeUtc) {
        $dotnet = Join-Path $env:USERPROFILE '.dotnet\dotnet.exe'
        if (!(Test-Path -LiteralPath $dotnet)) { $dotnet = 'dotnet' }
        & $dotnet build (Join-Path $repo 'src\AiDiskCleaner\AiDiskCleaner.csproj') -c SmokeTest --nologo -v quiet
        if ($LASTEXITCODE -ne 0) { throw 'Could not build the isolated WinUI smoke host' }
    }
}
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('dsh-ui-' + [guid]::NewGuid().ToString('N'))
$sample = Join-Path $testRoot 'Sample'
$nested = Join-Path $sample 'Travel'
$original = $env:DASHAOHUO_CONFIG_DIR
$env:DASHAOHUO_CONFIG_DIR = Join-Path $testRoot 'Config'
$process = $null
$element = [Windows.Automation.AutomationElement]
$scope = [Windows.Automation.TreeScope]::Descendants
function Find-Ui($property,$value) {
    $window.FindFirst($scope, [Windows.Automation.PropertyCondition]::new($property,$value))
}
function Wait-Ui([scriptblock]$probe, $description) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        $process.Refresh()
        if ($process.HasExited) { throw "App exited ($($process.ExitCode)) before $description" }
        if ($window -and $window.Current.ClassName -eq '#32770') {
            if ($desktopStartup) { throw 'Unexpected dialog during desktop startup' }
            throw (Find-Ui $element::AutomationIdProperty '65535').Current.Name
        }
        try { $match = & $probe; if ($match) { return $match } }
        catch [Windows.Automation.ElementNotAvailableException] { }
        Start-Sleep -Milliseconds 125
    } while ($watch.Elapsed.TotalSeconds -lt 18)
    if ($window -and !$desktopStartup) {
        $values = $window.FindAll($scope,[Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.AutomationId + ':' + $_.Current.Name + ':' + $_.Current.IsOffscreen } | Select-Object -Last 45
        Write-Output ($values -join ' | ') | Out-Host
    }
    throw "Timeout: $description"
}
function ById($id) { Wait-Ui { Find-Ui $element::AutomationIdProperty $id } $id }
function ByName($name) { Wait-Ui { Find-Ui $element::NameProperty $name } $name }
function Invoke-Ui($control) { $control.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
function Check-UnelevatedExit {
    # Simulate the one-shot relaunch losing its elevation. Must not prompt a second time.
    $app = Start-Process -FilePath $releaseExe -ArgumentList '--no-elevate' -WorkingDirectory (Split-Path -Parent $releaseExe) -PassThru -WindowStyle Hidden
    try {
        $watch = [Diagnostics.Stopwatch]::StartNew()
        while (!$app.WaitForExit(30)) {
            $app.Refresh()
            if ($app.MainWindowHandle -ne [IntPtr]::Zero) { throw 'Unelevated app opened a window' }
            if ($watch.Elapsed.TotalSeconds -gt 10) { throw 'Unelevated app did not exit' }
        }
        if ($app.ExitCode -ne 1) { throw "Expected unauthorized exit code 1, got $($app.ExitCode)" }
        if (Test-Path -LiteralPath $env:DASHAOHUO_CONFIG_DIR) { throw 'Unelevated app wrote configuration' }
        Write-Output 'PASS: Release rejected unelevated relaunch before opening UI or creating settings'
    } finally {
        if (!$app.HasExited) { $app.Kill(); [void]$app.WaitForExit(3000) }
        $app.Dispose()
    }
}
try {
    if (!$admin -and $desktopStartup) { Check-UnelevatedExit }
    [void][IO.Directory]::CreateDirectory($env:DASHAOHUO_CONFIG_DIR)
    if ($LegacySettings) {
        [IO.File]::WriteAllText((Join-Path $env:DASHAOHUO_CONFIG_DIR 'settings.json'),'{"UiRev":3,"RequestAdminOnStartup":true}')
    }
    $launchArgs = @()
    if (!$desktopStartup) {
        [void][IO.Directory]::CreateDirectory($nested)
        [IO.File]::WriteAllText((Join-Path $nested 'notes.txt'),'fixture')
        [IO.File]::WriteAllText((Join-Path $sample 'sample.tmp'),'preview')
        [IO.File]::WriteAllText((Join-Path $sample 'hidden.exe'),'fixture')
        [IO.File]::WriteAllText((Join-Path $sample 'hidden.dll'),'fixture')
        $launchArgs = @('--folder',('"' + $sample + '"'))
    }
    # A packaged terminal can pass its own identity to a child, redirecting WinUI's resource lookup.
    # Launch the unpackaged test executable with an ordinary desktop identity in that case.
    Add-Type -TypeDefinition 'using System;using System.Text;using System.Runtime.InteropServices;public static class UiTestHost{[DllImport("kernel32.dll",CharSet=CharSet.Unicode)]public static extern int GetCurrentPackageFullName(ref int len,StringBuilder name);}'
    $len=512
    if ([UiTestHost]::GetCurrentPackageFullName([ref]$len,[Text.StringBuilder]::new(512)) -eq 0) {
        $vars = [string[]]@(foreach ($key in 'SystemRoot','SystemDrive','USERPROFILE','LOCALAPPDATA','APPDATA','TEMP','TMP','DASHAOHUO_CONFIG_DIR','PATH','ProgramData','ProgramFiles','ProgramFiles(x86)','windir') {
            $key + '=' + [Environment]::GetEnvironmentVariable($key)
        })
        $startup = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]$desktopStartup; EnvironmentVariables=$vars}
        $result = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{
            CommandLine=(@(('"{0}"' -f $Executable)) + $launchArgs -join ' ')
            CurrentDirectory=(Split-Path -Parent $Executable)
            ProcessStartupInformation=$startup
        }
        if ($result.ReturnValue -ne 0) { throw "WinUI process creation failed: $($result.ReturnValue)" }
        $process = Get-Process -Id $result.ProcessId
    } elseif ($desktopStartup) {
        $process = Start-Process -PassThru -WindowStyle Hidden -FilePath $Executable -WorkingDirectory (Split-Path -Parent $Executable)
    } else {
        $process = Start-Process -WindowStyle Hidden -PassThru -FilePath $Executable -ArgumentList $launchArgs
    }
    $window = Wait-Ui { if ($process.MainWindowHandle -ne [IntPtr]::Zero) { $element::FromHandle($process.MainWindowHandle) } } 'window'
    if ($desktopStartup) {
        [void]$process.Handle
        $stop = Wait-Ui {
            if ($window.Current.IsOffscreen -or $window.Current.BoundingRectangle.IsEmpty) { return }
            $button = Find-Ui $element::AutomationIdProperty 'LaunchStop'
            $stage = Find-Ui $element::AutomationIdProperty 'LaunchStage'
            $progress = Find-Ui $element::AutomationIdProperty 'LaunchProgress'
            if (!$button -or $button.Current.IsOffscreen -or !$button.Current.IsEnabled) { return }
            if (!$stage.Current.Name -or $stage.Current.IsOffscreen -or !$progress -or $progress.Current.IsOffscreen) { return }
            foreach ($id in 'Search','Rows','PreviewButton') {
                $control = Find-Ui $element::AutomationIdProperty $id
                if ($control -and !$control.Current.IsOffscreen) { throw "Workspace control visible during startup: $id" }
            }
            return $button
        } 'visible startup progress with hidden workspace'
        Invoke-Ui $stop
    }
    $list = ById 'Rows'
    $preview = ById 'PreviewButton'
    [void](Wait-Ui {
        $launch = Find-Ui $element::AutomationIdProperty 'LaunchStop'
        (!$launch -or $launch.Current.IsOffscreen) -and !$list.Current.IsOffscreen -and $list.Current.IsEnabled
    } 'workspace revealed after startup')
    if ($desktopStartup) {
        $search = ById 'Search'
        $refresh = ById 'RefreshButton'
        [void](Wait-Ui {
            $empty = Find-Ui $element::AutomationIdProperty 'EmptyText'
            $refresh.Current.IsEnabled -and $search.Current.IsEnabled -and !$search.Current.IsOffscreen -and
                $empty.Current.Name -match '^\u5df2\u505c\u6b62\u626b\u63cf$'
        } 'scan stopped and controls enabled')
        if ($preview.Current.IsEnabled) { throw 'Desktop selection must start empty' }
        $query = $search.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
        $query.SetValue('startup-check')
        [void](Wait-Ui { $query.Current.Value -eq 'startup-check' } 'interactive search')
        if (!$process.CloseMainWindow() -or !$process.WaitForExit(8000)) { throw 'Desktop window did not exit normally' }
        if ($process.ExitCode -ne 0) { throw "Desktop process exited with code $($process.ExitCode)" }
        if (Test-Path -LiteralPath (Join-Path $env:DASHAOHUO_CONFIG_DIR 'first-crash.log')) { throw 'Desktop startup recorded an exception' }
        Write-Output "PASS: $Scenario ($hostLabel, startup progress, stopped scan, interactive workspace, clean exit)"
        return
    }
    $file = ByName 'sample.tmp'
    if ($preview.Current.IsEnabled) {throw 'Selection must start empty'}
    if ((Find-Ui $element::NameProperty 'hidden.exe') -or (Find-Ui $element::NameProperty 'hidden.dll')) {throw 'Binaries leaked into the directory listing'}
    if ($Scenario -eq 'UiRegressionCheck') {
        function Item-Row($name) {
            $row = ByName $name
            while ($row -and $row.Current.ControlType -ne [Windows.Automation.ControlType]::ListItem) {
                $row = [Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($row)
            }
            return $row
        }
        foreach ($itemName in 'Travel','sample.tmp','Travel') {
            $row = Item-Row $itemName
            $purpose = $row.FindFirst($scope,[Windows.Automation.PropertyCondition]::new($element::ControlTypeProperty,[Windows.Automation.ControlType]::Button))
            if (!$purpose -or $purpose.Current.IsOffscreen) { throw 'Purpose action missing' }
            Invoke-Ui $purpose
            [void](Wait-Ui {
                $title = Find-Ui $element::AutomationIdProperty 'PanelTitle'
                $path = Find-Ui $element::NameProperty (Join-Path $sample $itemName)
                $title -and !$title.Current.IsOffscreen -and $path -and !$path.Current.IsOffscreen
            } "visible item details for $itemName")
            if ((ById 'BackButton').Current.IsEnabled -or $preview.Current.IsEnabled) { throw 'Opening details navigated or selected an item' }
            Invoke-Ui (ById 'CloseDetail')
            [void](Wait-Ui {
                $title = Find-Ui $element::AutomationIdProperty 'PanelTitle'
                !$title -or $title.Current.IsOffscreen
            } 'dismissed details')
        }
        $row = Item-Row 'Travel'
        Invoke-Ui $row
        [void](ByName 'notes.txt')
        Invoke-Ui (ById 'BackButton')
        [void](ByName 'sample.tmp')
        $query = (ById 'Search').GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
        $query.SetValue('no-result-123')
        [void](Wait-Ui { if (!(Find-Ui $element::NameProperty 'sample.tmp')) { $true } } 'filter')
        $query.SetValue('')
        [void](ByName 'sample.tmp')
    }
    if ($Scenario -eq 'CleanupPresentationCheck') {
        $check = $list.FindFirst($scope,[Windows.Automation.AndCondition]::new(
            [Windows.Automation.PropertyCondition]::new($element::ControlTypeProperty,[Windows.Automation.ControlType]::CheckBox),
            [Windows.Automation.PropertyCondition]::new($element::NameProperty,'sample.tmp')))
        $toggle = $check.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern)
        if ($toggle.Current.ToggleState -ne [Windows.Automation.ToggleState]::Off) { throw 'Prechecked row' }
        $toggle.Toggle()
        [void](Wait-Ui { $preview.Current.IsEnabled } 'preview enabled')
        Invoke-Ui $preview
        $cancel = ById 'CloseButton'
        Invoke-Ui $cancel
        [void](Wait-Ui { $preview.Current.IsEnabled } 'cancelled preview')
        if ([IO.File]::ReadAllText((Join-Path $sample 'sample.tmp')) -ne 'preview') {throw 'Cancel changed the source'}
    }
    Write-Output "PASS: $Scenario ($hostLabel, folder scan completed)"
} finally {
    $record = Join-Path $env:DASHAOHUO_CONFIG_DIR 'first-crash.log'
    if (!$desktopStartup -and (Test-Path -LiteralPath $record)) { Get-Content -LiteralPath $record -Tail 14 | Out-Host }
    if ($process -and !$process.HasExited) {
        [void]$process.CloseMainWindow()
        if (!$process.WaitForExit(3500)) { $process.Kill(); [void]$process.WaitForExit(3000) }
    }
    $env:DASHAOHUO_CONFIG_DIR = $original
    $absolute = [IO.Path]::GetFullPath($testRoot)
    if ([IO.Directory]::Exists($absolute) -and [IO.Path]::GetDirectoryName($absolute) -eq [IO.Path]::GetTempPath().TrimEnd('\') -and [IO.Path]::GetFileName($absolute) -match '^dsh-ui-[0-9a-f]{32}$') {
        Remove-Item -LiteralPath $absolute -Recurse -Force
    }
}
