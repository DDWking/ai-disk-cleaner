#requires -Version 7.0
# Capture only our own synthetic window. Never copy pixels from the desktop.
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Output)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class QaCapture {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L,T,R,B; }
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr w, out Rect r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
    public static Rect PhysicalClientRect(IntPtr window) {
        // PrintWindow draws physical pixels; query the client rect in the same units.
        var previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        if (previous == IntPtr.Zero) throw new InvalidOperationException("Cannot use physical pixel coordinates");
        try {
            Rect rect;
            if (!GetClientRect(window, out rect) || rect.R <= 0 || rect.B <= 0)
                throw new InvalidOperationException("No client area");
            return rect;
        } finally { SetThreadDpiAwarenessContext(previous); }
    }
}
"@
$Output = [IO.Path]::GetFullPath($Output)
if (Test-Path -LiteralPath $Output) { throw 'Output must be a new file' }
$env:DASHAOHUO_CONFIG_DIR = Join-Path (Split-Path -Parent $Output) 'sample-config'
$start = [Diagnostics.Stopwatch]::StartNew()
$process = Start-Process -FilePath $Exe -ArgumentList '--sample','100k','--no-elevate' -PassThru -WindowStyle Normal
try {
    $window = [IntPtr]::Zero
    while ($start.Elapsed.TotalSeconds -lt 20 -and !$process.HasExited) {
        $process.Refresh()
        $window = $process.MainWindowHandle
        if ($window -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 80
    }
    if ($window -eq [IntPtr]::Zero) { throw 'No synthetic window' }
    $ready = $start.ElapsedMilliseconds
    for ($attempt = 0; $attempt -lt 5; $attempt++) {
        Start-Sleep -Milliseconds 500
        $process.Refresh()
        if ($process.HasExited -or $window -ne $process.MainWindowHandle) { throw 'Window changed' }
        $rect = [QaCapture]::PhysicalClientRect($window)
        $image = [Drawing.Bitmap]::new($rect.R, $rect.B, [Drawing.Imaging.PixelFormat]::Format24bppRgb)
        try {
            $g = [Drawing.Graphics]::FromImage($image)
            try {
                $dc = $g.GetHdc()
                try { $ok = [QaCapture]::PrintWindow($window, $dc, 3) } finally { $g.ReleaseHdc($dc) }
            } finally { $g.Dispose() }
            if (!$ok) { continue }
            $colors = [Collections.Generic.HashSet[int]]::new()
            for ($y=15; $y -lt $image.Height; $y+=13) {
                for ($x=12; $x -lt $image.Width; $x+=11) { [void]$colors.Add($image.GetPixel($x,$y).ToArgb()) }
            }
            if ($colors.Count -lt 20) { continue }
            $image.Save($Output,[Drawing.Imaging.ImageFormat]::Png)
            Write-Output $ready
            return
        } finally { $image.Dispose() }
    }
    throw 'No rendered image; check the interactive desktop and GPU driver.'
} finally {
    if (!$process.HasExited) {
        [void]$process.CloseMainWindow()
        if (!$process.WaitForExit(3500)) { $process.Kill() }
    }
    $process.Dispose()
}
