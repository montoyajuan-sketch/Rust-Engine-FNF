@echo off
setlocal
set "PROJECT_DIR=%~dp0.."
for %%I in ("%PROJECT_DIR%") do set "PROJECT_DIR=%%~fI"

set "EXE=%PROJECT_DIR%\rust-engine-fnf-freeplay.exe"
if not exist "%EXE%" (
  echo No se encontro el EXE de desarrollo.
  echo Primero ejecuta tools\build_windows.bat -nomobile
  pause
  exit /b 1
)

start "" "%EXE%"
exit /b 0
