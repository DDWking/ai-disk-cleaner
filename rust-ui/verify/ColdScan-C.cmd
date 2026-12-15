@echo off
setlocal DisableDelayedExpansion
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "if (-not ([Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {exit 1}"
if errorlevel 1 (
  echo Please right-click ColdScan-C.cmd and choose Run as administrator.
  pause
  exit /b 1
)
if not exist "%~dp0DashaoHuo.exe" exit /b 2
set "DASHAOHUO_CONFIG_DIR=%~dp0cold-C-%RANDOM%-%RANDOM%"
mkdir "%DASHAOHUO_CONFIG_DIR%"
if errorlevel 1 exit /b 3
echo Cold scan of C: with an isolated configuration. See Scan details in the app.
echo Results: "%DASHAOHUO_CONFIG_DIR%\rust-scan-C.log"
"%~dp0DashaoHuo.exe" --no-elevate C:\
endlocal
