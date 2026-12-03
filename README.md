# Rust Engine FNF 0.7.0h

[![Build](https://github.com/montoyajuan-sketch/Rust-Engine-FNF/actions/workflows/build.yml/badge.svg)](https://github.com/montoyajuan-sketch/Rust-Engine-FNF/actions/workflows/build.yml)

Engine de ritmo 2D desarrollado en Rust con Macroquad. El proyecto carga charts y recursos con estructura de Psych Engine e incluye sistemas de gameplay, menús, compatibilidad con scripts Lua y juego Online alojado por uno de los jugadores.

## Recursos del juego

La carpeta local assets/ es necesaria para ejecutar y empaquetar el juego, pero está excluida de Git. El repositorio oficial de Friday Night Funkin' publica el código bajo Apache 2.0, mientras que sus recursos (arte, audio, música y otros contenidos) tienen condiciones distintas y figuran como contenido propietario. No subas esos recursos ni contenido de mods sin permiso explícito. Añade localmente solo recursos cuya redistribución estés autorizado a realizar.

Referencias de licencia: [licencia del código de FNF](https://github.com/FunkinCrew/Funkin/blob/main/LICENSE.md) y [licencia de los recursos de FNF](https://github.com/FunkinCrew/funkin.assets/blob/main/LICENSE.md).

## Requisitos

- Rust stable y Cargo.
- Toolchain de compilación de Windows para generar el EXE.
- Node.js LTS y npm para ejecutar el puente del modo Online.
- Cloudflare Tunnel (cloudflared) y un túnel propio para alojar partidas Online.

Las dependencias Rust modificadas necesarias para compilar están en vendor/. Los avisos y licencias de terceros están en THIRD_PARTY_NOTICES.md y third_party/.

## Compilar Windows

Versión oficial sin controles móviles:

~~~bat
tools\build_windows.bat -nomobile
~~~

Vista previa de escritorio con controles móviles habilitados para pruebas:

~~~bat
tools\build_windows.bat
~~~

También puedes compilar directamente:

~~~powershell
cargo build --release --locked --no-default-features
cargo fmt --all -- --check
~~~

La feature mobile-controls está activada por defecto para conservar los controles en compilaciones móviles. Usa --no-default-features para excluirla en Windows.

Las pruebas cargo test requieren la carpeta local assets/ para validar los atlas y recursos. La compilación en sí no necesita assets: los XML de los atlas se leen en tiempo de ejecución.

Los paquetes generados se guardan en dist/, carpeta local excluida del repositorio. Para iniciar el EXE de desarrollo usa tools/run_dev.bat después de compilar.

## Compilación automática con GitHub Actions

El flujo .github/workflows/build.yml compila en Windows x64 cada push a main, cada pull request y cada tag v*. También puede lanzarse manualmente desde la pestaña Actions con la opción de generar la vista previa con controles móviles.

El artefacto descargable contiene el EXE, el runtime Online y las dependencias npm, pero no incluye assets/ ni mods/. Añade tu carpeta assets/ autorizada junto al EXE antes de jugar. El repositorio no redistribuye recursos del juego ni contenido de terceros.

Los tags con formato v* publican además el ZIP en la sección Releases del repositorio.

## Línea de comandos

El EXE acepta argumentos para iniciar una canción sin pasar por el título ni por Freeplay. Es útil para capturas automáticas y para probar charts concretos:

~~~bat
"Rust Engine FNF.exe" --song 2hot --difficulty normal --render --fps 60 --exit-after-render
"Rust Engine FNF.exe" --chart "mods/My Pack/data/custom/custom-hard.json" --render
"Rust Engine FNF.exe" --render-folder "mods/My Pack" --fps 60 --exit-after-render
~~~

- `--song <cancion>`: nombre o clave de Freeplay (por ejemplo `2hot` o `Lit Up`).
- `--chart <archivo>`: inicia un chart JSON directo, sin resolverlo contra Freeplay.
- `--render-folder <carpeta>`: renderiza todos los charts `.json` de la carpeta, incluidas subcarpetas de un modpack. Implica `--render`.
- `--difficulty <nombre>`: `Easy`, `Normal` o `Hard`; por defecto usa `Normal`.
- `--render`: activa Classic Rendering Mode solo durante esa ejecución.
- `--fps <1-1000>`, `--quality <1-100>` y `--lossless`: ajustan la captura clásica sin guardar los cambios en `save/client_prefs.json`.
- `--exit-after-render`: cierra el juego cuando termina la captura (o el lote completo de `--render-folder`).

Durante una captura clásica el juego activa botplay automáticamente, igual que JS Engine, para que el render no dependa de entradas del usuario ni de la preferencia Botplay. Al terminar aparece la pantalla **Rendering Complete**, con la canción, los frames, el tiempo tomado y la ruta de salida; pulsa ENTER para continuar. En el menú **Game Rendering → Render Song Folder** puedes elegir una carpeta con el selector nativo: el juego renderiza cada chart en orden, muestra el progreso entre canciones y permite detener el lote con ESC.

Las capturas se guardan en `assets/gameRenders/<cancion>/` con sufijos `-2`, `-3`… si la carpeta ya existe. En renders por carpeta se añade la dificultad al nombre (`<cancion>-hard`, `<cancion>-normal`). Usa `--help` para ver la lista completa.

## Modo Online

El código del puente y sus pruebas están en online-runtime/. Desde esa carpeta ejecuta npm ci --omit=dev. Instala Node.js y Cloudflare Tunnel, y configura tu propio túnel copiando cloudflared.example.yml a cloudflared.yml.

Las invitaciones usan `CODIGO;wss://host`. El puente rechaza servidores remotos sin TLS; `ws://` solo se acepta para localhost durante pruebas. Cuando el host ofrece un mod, stage o skin, el invitado debe confirmar la descarga en un diálogo nativo antes de que se instale.

No compartas cloudflared.yml, el JSON de credenciales ni los archivos ejecutables del runtime. Consulta online-runtime/README.md para los pasos.

## Herramientas

- tools/process_note_textures.py: regenera los atlas de notas y note splashes. Requiere Pillow y NumPy; instala con python -m pip install -r tools/requirements.txt.
- tools/build_windows.bat: crea paquetes Windows.
- tools/run_dev.bat: ejecuta el EXE compilado localmente.

## Estructura

- src/: código Rust del motor.
- assets/: recursos de gameplay, menús, canciones, sonidos y datos.
- mods/: packs de canciones, personajes, stages y scripts instalados localmente.
- online-runtime/: puente Colyseus y pruebas del modo Online.
- vendor/: dependencias Rust parcheadas localmente.
- android/: configuración y recursos de compilación Android.
- third_party/: licencias y avisos de componentes externos.
- tools/: scripts de compilación y mantenimiento.

## Exclusiones locales

dist/, sources/, save/ y mods/ contienen, respectivamente, compilaciones/paquetes, repositorios de referencia, preferencias/copias de seguridad y contenido de mods instalado localmente. Se mantienen fuera de Git para evitar publicar binarios generados, copias completas de otros proyectos, contenido de terceros y datos personales.
