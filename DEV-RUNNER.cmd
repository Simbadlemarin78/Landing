@echo off
rem Lance la boucle de developpement de Landing (voir scripts\dev-runner.ps1).
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\dev-runner.ps1"
pause
