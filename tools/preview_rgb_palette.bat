@echo off
setlocal EnableExtensions
title Rust Engine - RGB Palette Preview

set "PROJECT_DIR=%~dp0.."
for %%I in ("%PROJECT_DIR%") do set "PROJECT_DIR=%%~fI"

set "TOOLS_HOME=%RUST_ENGINE_TOOLS_HOME%"
if not defined TOOLS_HOME if exist "D:\RustEngine-Tools\activate.cmd" set "TOOLS_HOME=D:\RustEngine-Tools"
if defined TOOLS_HOME if exist "%TOOLS_HOME%\activate.cmd" call "%TOOLS_HOME%\activate.cmd"

if not defined RC if defined TOOLS_HOME if exist "%TOOLS_HOME%\android-sdk\ndk\30.0.16248370\toolchains\llvm\prebuilt\windows-x86_64\bin\llvm-rc.exe" set "RC=%TOOLS_HOME%\android-sdk\ndk\30.0.16248370\toolchains\llvm\prebuilt\windows-x86_64\bin\llvm-rc.exe"

where cargo >nul 2>nul
if errorlevel 1 (
  echo [ERROR] Cargo no esta disponible. Instala Rust stable o configura RUST_ENGINE_TOOLS_HOME.
  pause
  exit /b 1
)

cd /d "%PROJECT_DIR%"
cargo run --no-default-features --features rgb-palette-preview --bin rgb_palette_preview
if errorlevel 1 (
  echo.
  echo [ERROR] No se pudo iniciar RGB Palette Preview.
  pause
  exit /b 1
)
