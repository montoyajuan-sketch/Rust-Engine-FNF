# Herramientas de desarrollo

## Compilar Windows

Desde la raíz del proyecto:

~~~bat
tools\build_windows.bat -nomobile
~~~

Usa --no-default-features para compilar la versión de Windows sin controles móviles. Sin argumentos compila la vista previa de escritorio con mobile-controls.

Requisitos: Rust stable con Cargo y toolchain de Windows. Si RUST_ENGINE_TOOLS_HOME apunta a una instalación que contiene activate.cmd, el script la activa antes de compilar. Por defecto usa target/; se puede cambiar la carpeta de compilación con RUST_ENGINE_BUILD_ROOT.

El paquete de salida se escribe en dist/, que está excluido del repositorio. Si Node.js y npm están instalados, el script también ejecuta npm ci --omit=dev en el runtime online empaquetado.

## Ejecutar el EXE de desarrollo

~~~bat
tools\run_dev.bat
~~~

Primero compila con tools\build_windows.bat -nomobile.

## Vista previa RGB nativa (Rust)

Ejecuta:

~~~bat
tools\preview_rgb_palette.bat
~~~

La herramienta usa el codigo tools/rgb_palette_preview.rs, se compila con la feature rgb-palette-preview y se abre como una ventana nativa de Macroquad. Usa el selector de archivos rfd para cargar un atlas PNG, muestra la plantilla y el resultado, permite cambiar entre paletas Normal/Pixel, aplicar morado/azul/verde/rojo, activar pixelado 6×6, restaurar los colores originales y guardar el resultado como PNG.

La transformación reproduce la fórmula RGBPalette de Psych Engine (min(r·R + g·G + b·B, 1)) y conserva el canal alfa original. El procesamiento se realiza en memoria local; no hay servidor ni subida de archivos. El límite es de 64 MB y 40 megapíxeles.

Se reutilizan Macroquad, rfd y la misma versión de image que ya utiliza Macroquad. La herramienta admite PNG, que es el formato de los atlas de notas y splashes.

## Recoloreado RGB de notas y splashes

Rust Engine ya no necesita PNG precocinados para las variantes RGB. Durante la carga de la canci├│n genera las texturas en memoria desde los atlas originales y las paletas `arrowRGB` / `arrowRGBPixel` guardadas en `ClientPrefs`.

Los atlas originales de sustains y los hold covers se conservan sin recolorear. `Disable Note RGB` desactiva el recoloreado de notas y splashes.

`tools/process_note_textures.js` queda ├║nicamente para regenerar variantes de hold covers a partir de `assets/images/noteHoldCovers/holdCoverPurple.png`; ya no genera PNG de notas ni splashes.

Para comprobar las plantillas de hold covers sin escribir archivos:

~~~powershell
node tools/process_note_textures.js --dry-run
~~~

`--root RUTA` permite probar el proceso sobre una copia aislada del ├írbol `assets/`.