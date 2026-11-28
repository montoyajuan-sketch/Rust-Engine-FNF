@echo off
setlocal
cd /d "%~dp0"
if not exist "%~dp0Rust Engine FNF.exe" (
  echo No se encontro Rust Engine FNF.exe.
  echo Manten el EXE junto a las carpetas assets y save.
  pause
  exit /b 1
)
start "" "%~dp0Rust Engine FNF.exe"
exit /b 0
