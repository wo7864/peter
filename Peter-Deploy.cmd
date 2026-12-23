@echo off
setlocal
cd /d "%~dp0" || exit /b 1
curl.exe -s --max-time 3 -o NUL http://127.0.0.1:7878/api/health
if not errorlevel 1 (
    echo Peter is already listening on port 7878. No changes made.
    pause
    exit /b 1
)
set "shell=pwsh.exe"
where.exe pwsh.exe >NUL 2>&1 || set "shell=powershell.exe"
echo Building Peter. Keep this window open while Peter is running.
"%shell%" -NoProfile -File "%~dp0scripts\peter-supervisor.ps1" -DisableEmuWatchdog
if errorlevel 1 (
    echo Peter could not start. Check the error above.
    pause
    exit /b 1
)
