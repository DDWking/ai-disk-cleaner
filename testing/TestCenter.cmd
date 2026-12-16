@echo off
pwsh -NoProfile -ExecutionPolicy Bypass -File "%~dp0run.ps1" -Open %*
set "result=%errorlevel%"
if not "%result%"=="0" pause
exit /b %result%
