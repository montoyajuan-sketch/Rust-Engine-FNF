# Rust Engine FNF 0.7.0h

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

Versión oficial sin código ni controles móviles:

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

Los paquetes generados se guardan en dist/, carpeta local excluida del repositorio. Para iniciar el EXE de desarrollo usa tools/run_dev.bat después de compilar.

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
