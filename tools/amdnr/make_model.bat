@echo off
rem The neural render's model for a Radeon, made on this PC from your own nvngx_dlssnr.dll (310.9.16 or 310.8.0).
rem Start it: it takes model-tools\nvngx_dlssnr_310.9.16.dll when that is there, else it asks for the DLL (or drop the DLL here).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0model-tools\make_model.ps1" "%~1"
pause
