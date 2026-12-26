@echo off
title Build FirmX Installer
cd /d "%~dp0"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0build_installer.ps1"
if errorlevel 1 (
    echo.
    echo Build failed. Press any key to close...
    pause >nul
)
