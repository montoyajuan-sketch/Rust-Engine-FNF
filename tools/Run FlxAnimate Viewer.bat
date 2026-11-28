@echo off
setlocal
if not exist "%~dp0FlxAnimate Viewer.exe" (
  echo No se encontro FlxAnimate Viewer.exe en esta carpeta.
  pause
  exit /b 1
)
start "" "%~dp0FlxAnimate Viewer.exe"
