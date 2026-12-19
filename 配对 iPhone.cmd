@echo off
setlocal
cd /d "%~dp0" || exit /b 1
where node.exe >nul 2>&1 || (echo Please install Node.js 24 LTS first. & pause & exit /b 1)
if not exist "pilot-private\windows.id" (
  node.exe windows.mjs init
) else (
  node.exe windows.mjs pair
)
pause
