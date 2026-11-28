@echo off
setlocal EnableExtensions
title Build Rust Engine FNF - Windows

set "PROJECT_DIR=%~dp0.."
for %%I in ("%PROJECT_DIR%") do set "PROJECT_DIR=%%~fI"

set "APP_VERSION=0.7.0h"
set "MODE=mobile-preview"
set "FEATURE_ARGS=--features mobile-controls"
set "OUTPUT_DIR=%PROJECT_DIR%\dist\Rust Engine FNF %APP_VERSION% - PC MobilePreview"
set "TARGET_NAME=psych-windows-mobile-preview"

if /I "%~1"=="-nomobile" (
  set "MODE=official-windows"
  set "FEATURE_ARGS=--no-default-features"
  set "OUTPUT_DIR=%PROJECT_DIR%\dist\Rust Engine FNF %APP_VERSION% - PC"
  set "TARGET_NAME=psych-windows-nomobile"
) else if not "%~1"=="" (
  echo [ERROR] Argumento no reconocido: %~1
  echo Uso: tools\build_windows.bat [-nomobile]
  exit /b 2
)

if defined RUST_ENGINE_TOOLS_HOME if exist "%RUST_ENGINE_TOOLS_HOME%\activate.cmd" (
  call "%RUST_ENGINE_TOOLS_HOME%\activate.cmd"
  if errorlevel 1 exit /b 1
)

where cargo >nul 2>nul
if errorlevel 1 (
  echo [ERROR] Cargo no esta en PATH. Instala Rust o configura RUST_ENGINE_TOOLS_HOME.
  exit /b 1
)

set "TARGET_DIR=%PROJECT_DIR%\target\%TARGET_NAME%"
if defined RUST_ENGINE_BUILD_ROOT set "TARGET_DIR=%RUST_ENGINE_BUILD_ROOT%\%TARGET_NAME%"

cd /d "%PROJECT_DIR%"
if not exist "%PROJECT_DIR%\assets\images" (
  echo [ERROR] Falta la carpeta local assets\images.
  echo El repositorio no distribuye los recursos del juego; configura tus recursos autorizados localmente.
  exit /b 1
)
set "RUSTFLAGS=-C target-feature=+crt-static"

echo.
if "%MODE%"=="official-windows" (
  echo [1/4] Compilando Windows sin controles moviles...
) else (
  echo [1/4] Compilando vista previa de controles moviles...
)

cargo build --release --locked %FEATURE_ARGS% --target-dir "%TARGET_DIR%"
if errorlevel 1 exit /b 1

set "RELEASE_EXE=%TARGET_DIR%\release\rust-engine-fnf.exe"
if not exist "%RELEASE_EXE%" (
  echo [ERROR] No se genero el ejecutable Release.
  exit /b 1
)

if "%MODE%"=="official-windows" (
  echo [2/4] Actualizando el EXE de desarrollo...
  copy /y "%RELEASE_EXE%" "%PROJECT_DIR%\rust-engine-fnf-freeplay.exe" >nul
  if errorlevel 1 exit /b 1
) else (
  echo [2/4] Conservando el EXE oficial de desarrollo...
)

echo.
echo [3/4] Creando paquete portable...
if exist "%OUTPUT_DIR%" rmdir /s /q "%OUTPUT_DIR%"
mkdir "%OUTPUT_DIR%"
if errorlevel 1 exit /b 1

copy /y "%RELEASE_EXE%" "%OUTPUT_DIR%\Rust Engine FNF.exe" >nul
if errorlevel 1 exit /b 1

if "%MODE%"=="official-windows" (
  robocopy "%PROJECT_DIR%\assets" "%OUTPUT_DIR%\assets" /E /COPY:DAT /R:2 /W:2 /NFL /NDL /NJH /NJS /NP /XD "%PROJECT_DIR%\assets\images\androidcontrols"
) else (
  robocopy "%PROJECT_DIR%\assets" "%OUTPUT_DIR%\assets" /E /COPY:DAT /R:2 /W:2 /NFL /NDL /NJH /NJS /NP
)
if errorlevel 8 exit /b 1

robocopy "%PROJECT_DIR%\online-runtime" "%OUTPUT_DIR%\online-runtime" /E /COPY:DAT /R:2 /W:2 /NFL /NDL /NJH /NJS /NP /XD "%PROJECT_DIR%\online-runtime\node_modules" "%PROJECT_DIR%\online-runtime\save" /XF node.exe cloudflared.exe cloudflared.yml *.log
if errorlevel 8 exit /b 1

if exist "%PROJECT_DIR%\online-runtime\cloudflared.example.yml" (
  copy /y "%PROJECT_DIR%\online-runtime\cloudflared.example.yml" "%OUTPUT_DIR%\online-runtime\cloudflared.yml" >nul
)

if exist "%PROJECT_DIR%\Jugar.bat" copy /y "%PROJECT_DIR%\Jugar.bat" "%OUTPUT_DIR%\Jugar.bat" >nul
if exist "%PROJECT_DIR%\LEEME-portable.txt" copy /y "%PROJECT_DIR%\LEEME-portable.txt" "%OUTPUT_DIR%\LEEME.txt" >nul

where npm >nul 2>nul
if not errorlevel 1 (
  if exist "%OUTPUT_DIR%\online-runtime\package.json" (
    pushd "%OUTPUT_DIR%\online-runtime"
    call npm ci --omit=dev
    if errorlevel 1 (
      popd
      echo [WARNING] No se pudieron instalar las dependencias del modo Online.
      echo Ejecuta npm ci --omit=dev dentro de online-runtime.
    ) else (
      popd
    )
  )
) else (
  echo [WARNING] npm no esta instalado; el modo Online necesitara npm ci en el paquete.
)

echo.
echo [4/4] Verificando el paquete...
if not exist "%OUTPUT_DIR%\Rust Engine FNF.exe" exit /b 1
if not exist "%OUTPUT_DIR%\assets\images" exit /b 1
if not exist "%OUTPUT_DIR%\assets\songs" exit /b 1
if not exist "%OUTPUT_DIR%\online-runtime\bridge.js" exit /b 1

if "%MODE%"=="official-windows" if exist "%OUTPUT_DIR%\assets\images\androidcontrols" (
  echo [ERROR] Se copiaron recursos moviles al paquete oficial.
  exit /b 1
)

echo.
echo ==========================================
if "%MODE%"=="official-windows" (
  echo  WINDOWS OFICIAL - SIN CONTROLES MOVILES
) else (
  echo  WINDOWS PREVIEW - MOBILE CONTROLS
)
echo  %OUTPUT_DIR%
echo ==========================================
exit /b 0
