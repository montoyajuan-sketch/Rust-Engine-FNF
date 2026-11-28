use image::{ColorType, ImageFormat};
use macroquad::prelude::*;
use macroquad::texture::Image as MacroquadImage;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 40_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaletteMode {
    Normal,
    Pixel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Purple,
    Blue,
    Green,
    Red,
}

impl Lane {
    const ALL: [Lane; 4] = [Lane::Purple, Lane::Blue, Lane::Green, Lane::Red];

    fn label(self) -> &'static str {
        match self {
            Self::Purple => "Morado  <-",
            Self::Blue => "Azul    v",
            Self::Green => "Verde   ^",
            Self::Red => "Rojo    ->",
        }
    }

    fn short_name(self) -> &'static str {
        match self {
            Self::Purple => "Morado",
            Self::Blue => "Azul",
            Self::Green => "Verde",
            Self::Red => "Rojo",
        }
    }

    fn swatch(self) -> Color {
        match self {
            Self::Purple => Color::from_rgba(194, 75, 153, 255),
            Self::Blue => Color::from_rgba(0, 223, 255, 255),
            Self::Green => Color::from_rgba(18, 218, 5, 255),
            Self::Red => Color::from_rgba(249, 57, 63, 255),
        }
    }
}

struct AppState {
    source: Option<MacroquadImage>,
    output: Option<MacroquadImage>,
    source_texture: Option<Texture2D>,
    output_texture: Option<Texture2D>,
    loaded_path: Option<PathBuf>,
    mode: PaletteMode,
    lane: Lane,
    pixelate: bool,
    is_original: bool,
    status: String,
    status_ok: bool,
}

impl AppState {
    fn new() -> Self {
        Self {
            source: None,
            output: None,
            source_texture: None,
            output_texture: None,
            loaded_path: None,
            mode: PaletteMode::Normal,
            lane: Lane::Purple,
            pixelate: false,
            is_original: true,
            status: "Abre un atlas PNG para comenzar.".to_string(),
            status_ok: true,
        }
    }

    fn set_status(&mut self, message: impl Into<String>, ok: bool) {
        self.status = message.into();
        self.status_ok = ok;
    }

    fn load_path(&mut self, path: PathBuf) {
        match read_png(&path) {
            Ok(image) => {
                let source_texture = Texture2D::from_image(&image);
                source_texture.set_filter(FilterMode::Nearest);
                let output_texture = Texture2D::from_image(&image);
                output_texture.set_filter(FilterMode::Nearest);
                let (width, height) = (image.width, image.height);

                self.source = Some(image.clone());
                self.output = Some(image);
                self.source_texture = Some(source_texture);
                self.output_texture = Some(output_texture);
                self.loaded_path = Some(path);
                self.is_original = true;
                self.set_status(
                    format!("PNG cargado: {width} x {height}. Elige una paleta."),
                    true,
                );
            }
            Err(error) => self.set_status(error, false),
        }
    }

    fn apply(&mut self) {
        let Some(source) = self.source.as_ref() else {
            self.set_status("Primero abre una imagen PNG.", false);
            return;
        };

        let result = recolor_image(source, self.mode, self.lane, self.pixelate);
        let texture = Texture2D::from_image(&result);
        texture.set_filter(FilterMode::Nearest);
        self.output = Some(result);
        self.output_texture = Some(texture);
        self.is_original = false;

        let mode = if self.mode == PaletteMode::Pixel {
            "Pixel"
        } else {
            "Normal"
        };
        self.set_status(
            format!(
                "Paleta {} ({mode}) aplicada. Alfa conservado.",
                self.lane.short_name()
            ),
            true,
        );
    }

    fn restore_original(&mut self) {
        let Some(source) = self.source.as_ref() else {
            self.set_status("Primero abre una imagen PNG.", false);
            return;
        };

        let original = source.clone();
        let texture = Texture2D::from_image(&original);
        texture.set_filter(FilterMode::Nearest);
        self.output = Some(original);
        self.output_texture = Some(texture);
        self.is_original = true;
        self.set_status("Colores originales restaurados.", true);
    }

    fn export_png(&mut self) {
        let Some(output) = self.output.as_ref() else {
            self.set_status("No hay una imagen para guardar.", false);
            return;
        };

        #[cfg(not(target_os = "android"))]
        {
            let Some(mut path) = rfd::FileDialog::new()
                .add_filter("Imagen PNG", &["png"])
                .set_title("Guardar resultado RGB")
                .set_file_name("rgb-preview.png")
                .save_file()
            else {
                return;
            };

            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            {
                path.set_extension("png");
            }

            match image::save_buffer_with_format(
                &path,
                &output.bytes,
                output.width as u32,
                output.height as u32,
                ColorType::Rgba8,
                ImageFormat::Png,
            ) {
                Ok(()) => self.set_status(format!("PNG guardado: {}", path.display()), true),
                Err(error) => self.set_status(format!("No se pudo guardar el PNG: {error}"), false),
            }
        }

        #[cfg(target_os = "android")]
        self.set_status("Exportar PNG no esta disponible en Android.", false);
    }
}

fn window_conf() -> Conf {
    Conf {
        window_title: "Rust Engine - RGB Palette Preview".to_string(),
        window_width: 1360,
        window_height: 860,
        window_resizable: true,
        high_dpi: true,
        ..Default::default()
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    let mut app = AppState::new();
    loop {
        clear_background(rgb(12, 13, 18));
        let screen_w = screen_width();
        let screen_h = screen_height();
        draw_header(screen_w);

        let margin = 24.0;
        let content_y = 108.0;
        let content_h = (screen_h - content_y - 22.0).max(360.0);
        let sidebar_w = 300.0_f32.min((screen_w - 80.0).max(250.0));
        let sidebar = Rect::new(margin, content_y, sidebar_w, content_h);
        let preview_x = sidebar.x + sidebar.w + 18.0;
        let preview_w = (screen_w - preview_x - margin).max(260.0);
        let preview = Rect::new(preview_x, content_y, preview_w, content_h);

        draw_sidebar(&mut app, sidebar);
        draw_preview(&app, preview);
        next_frame().await;
    }
}

fn draw_header(screen_w: f32) {
    draw_text(
        "RUST ENGINE  /  TOOLS",
        25.0,
        30.0,
        12.0,
        rgb(181, 160, 255),
    );
    draw_text("RGB Palette Preview", 24.0, 70.0, 34.0, rgb(244, 244, 250));
    draw_text(
        "Prueba los colores RGB de notas, splashes y hold covers.",
        26.0,
        94.0,
        14.0,
        rgb(156, 163, 181),
    );

    let badge = Rect::new(screen_w - 204.0, 36.0, 178.0, 30.0);
    draw_rectangle(badge.x, badge.y, badge.w, badge.h, rgb(23, 39, 35));
    draw_rectangle_lines(badge.x, badge.y, badge.w, badge.h, 1.0, rgb(57, 103, 82));
    draw_text(
        "LOCAL  -  SIN SUBIDAS",
        badge.x + 12.0,
        badge.y + 20.0,
        11.0,
        rgb(131, 223, 177),
    );
}

fn draw_sidebar(app: &mut AppState, panel: Rect) {
    draw_panel(panel);
    let left = panel.x + 16.0;
    let width = panel.w - 32.0;
    let mut y = panel.y + 27.0;

    section_title("1. IMAGEN DE PLANTILLA", left, y);
    y += 15.0;
    if button(
        Rect::new(left, y, width, 42.0),
        "Abrir imagen PNG...",
        true,
        true,
    ) {
        #[cfg(not(target_os = "android"))]
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Imagen PNG", &["png"])
            .set_title("Seleccionar atlas o plantilla RGB")
            .pick_file()
        {
            app.load_path(path);
        }
        #[cfg(target_os = "android")]
        app.set_status(
            "El selector de archivos no esta disponible en Android.",
            false,
        );
    }

    y += 55.0;
    let file_label = app
        .loaded_path
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("Ningun archivo seleccionado");
    draw_text(
        &truncate_text(file_label, 31),
        left + 1.0,
        y,
        11.0,
        rgb(156, 163, 181),
    );

    y += 23.0;
    divider(left, y, width);
    y += 25.0;
    section_title("2. TIPO DE PALETA", left, y);
    y += 14.0;

    let mode_gap = 8.0;
    let mode_w = (width - mode_gap) / 2.0;
    if button(
        Rect::new(left, y, mode_w, 36.0),
        "Normal",
        app.mode == PaletteMode::Normal,
        true,
    ) {
        app.mode = PaletteMode::Normal;
        if !app.is_original {
            app.apply();
        }
    }
    if button(
        Rect::new(left + mode_w + mode_gap, y, mode_w, 36.0),
        "Pixel",
        app.mode == PaletteMode::Pixel,
        true,
    ) {
        app.mode = PaletteMode::Pixel;
        if !app.is_original {
            app.apply();
        }
    }

    y += 58.0;
    section_title("3. APLICAR COLOR", left, y);
    y += 14.0;
    let lane_gap = 8.0;
    let lane_w = (width - lane_gap) / 2.0;
    for (index, lane) in Lane::ALL.iter().copied().enumerate() {
        let column = index % 2;
        let row = index / 2;
        let rect = Rect::new(
            left + column as f32 * (lane_w + lane_gap),
            y + row as f32 * 47.0,
            lane_w,
            39.0,
        );
        if lane_button(rect, lane, app.lane == lane) {
            app.lane = lane;
            app.apply();
        }
    }

    y += 108.0;
    let checkbox_rect = Rect::new(left, y, 20.0, 20.0);
    let mouse = mouse_position();
    let checkbox_hover = checkbox_rect.contains(vec2(mouse.0, mouse.1));
    draw_rectangle(
        checkbox_rect.x,
        checkbox_rect.y,
        checkbox_rect.w,
        checkbox_rect.h,
        if app.pixelate {
            rgb(76, 62, 112)
        } else {
            rgb(32, 35, 46)
        },
    );
    draw_rectangle_lines(
        checkbox_rect.x,
        checkbox_rect.y,
        checkbox_rect.w,
        checkbox_rect.h,
        1.0,
        if checkbox_hover {
            rgb(181, 160, 255)
        } else {
            rgb(72, 77, 94)
        },
    );
    if app.pixelate {
        draw_text(
            "x",
            checkbox_rect.x + 5.0,
            checkbox_rect.y + 15.0,
            15.0,
            WHITE,
        );
    }
    draw_text(
        "Pixelar en bloques 6 x 6",
        left + 29.0,
        y + 15.0,
        12.0,
        rgb(197, 200, 213),
    );
    if checkbox_hover && is_mouse_button_pressed(MouseButton::Left) {
        app.pixelate = !app.pixelate;
        if !app.is_original {
            app.apply();
        }
    }

    y += 31.0;
    draw_text(
        "Usa R, G y B como mascaras; conserva el alfa.",
        left,
        y,
        10.0,
        rgb(132, 139, 157),
    );
    y += 22.0;
    divider(left, y, width);
    y += 18.0;

    if button(
        Rect::new(left, y, width, 40.0),
        "Aplicar colores RGB",
        true,
        app.source.is_some(),
    ) {
        app.apply();
    }
    y += 48.0;
    if button(
        Rect::new(left, y, width, 38.0),
        "Colores originales",
        false,
        app.source.is_some(),
    ) {
        app.restore_original();
    }
    y += 46.0;
    if button(
        Rect::new(left, y, width, 38.0),
        "Guardar resultado PNG",
        false,
        app.output.is_some(),
    ) {
        app.export_png();
    }

    let status_y = (panel.y + panel.h - 43.0).max(y + 2.0);
    if status_y + 30.0 <= panel.y + panel.h - 8.0 {
        draw_rectangle(left, status_y, width, 27.0, rgb(17, 19, 27));
        draw_rectangle_lines(left, status_y, width, 27.0, 1.0, rgb(48, 52, 67));
        let color = if app.status_ok {
            rgb(131, 223, 177)
        } else {
            rgb(255, 145, 145)
        };
        draw_text(
            &truncate_text(&app.status, 38),
            left + 8.0,
            status_y + 18.0,
            10.0,
            color,
        );
    }
}

fn draw_preview(app: &AppState, panel: Rect) {
    draw_panel(panel);
    let left = panel.x + 16.0;
    let top = panel.y + 27.0;
    draw_text("VISTA PREVIA", left, top, 13.0, rgb(230, 232, 241));

    let dimensions = app
        .source
        .as_ref()
        .map(|img| format!("{} x {} px", img.width, img.height))
        .unwrap_or_else(|| "Esperando una imagen...".to_string());
    draw_text(
        &dimensions,
        panel.x + panel.w - dimensions.len() as f32 * 6.0 - 17.0,
        top,
        11.0,
        rgb(156, 163, 181),
    );

    let gap = 12.0;
    let card_y = panel.y + 48.0;
    let card_h = (panel.h - 68.0).max(250.0);
    let card_w = (panel.w - 32.0 - gap) / 2.0;
    draw_preview_card(
        Rect::new(left, card_y, card_w, card_h),
        "PLANTILLA",
        "Original",
        app.source_texture.as_ref(),
        app.source.as_ref(),
    );

    let label = if app.is_original {
        "Colores originales".to_string()
    } else {
        let mode = if app.mode == PaletteMode::Pixel {
            "Pixel"
        } else {
            "Normal"
        };
        format!("{} - {mode}", app.lane.short_name())
    };
    draw_preview_card(
        Rect::new(left + card_w + gap, card_y, card_w, card_h),
        "RESULTADO",
        &label,
        app.output_texture.as_ref(),
        app.output.as_ref(),
    );

    draw_text(
        "Los archivos se procesan localmente; no se envian a Internet.",
        left,
        panel.y + panel.h - 10.0,
        10.0,
        rgb(119, 126, 145),
    );
}

fn draw_preview_card(
    rect: Rect,
    title: &str,
    subtitle: &str,
    texture: Option<&Texture2D>,
    image: Option<&MacroquadImage>,
) {
    draw_rectangle(rect.x, rect.y, rect.w, rect.h, rgb(16, 18, 26));
    draw_rectangle_lines(rect.x, rect.y, rect.w, rect.h, 1.0, rgb(48, 52, 67));
    draw_text(
        title,
        rect.x + 11.0,
        rect.y + 23.0,
        11.0,
        rgb(223, 225, 235),
    );
    draw_text(
        subtitle,
        rect.x + rect.w - subtitle.len() as f32 * 6.0 - 10.0,
        rect.y + 23.0,
        10.0,
        rgb(156, 163, 181),
    );

    let checker = Rect::new(rect.x + 9.0, rect.y + 36.0, rect.w - 18.0, rect.h - 47.0);
    draw_checkerboard(checker);

    match (texture, image) {
        (Some(texture), Some(image)) => {
            let source_w = image.width as f32;
            let source_h = image.height as f32;
            let scale = (checker.w / source_w).min(checker.h / source_h).min(1.0);
            let draw_w = source_w * scale;
            let draw_h = source_h * scale;
            let x = checker.x + (checker.w - draw_w) * 0.5;
            let y = checker.y + (checker.h - draw_h) * 0.5;
            draw_texture_ex(
                texture,
                x,
                y,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(draw_w, draw_h)),
                    ..Default::default()
                },
            );
        }
        _ => {
            draw_centered_text(
                if title == "PLANTILLA" {
                    "Tu imagen aparecera aqui"
                } else {
                    "El resultado aparecera aqui"
                },
                checker,
                16.0,
                rgb(156, 163, 181),
            );
            draw_centered_text(
                "Abre un atlas PNG para comenzar",
                Rect::new(checker.x, checker.y + 24.0, checker.w, 30.0),
                11.0,
                rgb(119, 126, 145),
            );
        }
    }
}

fn draw_checkerboard(rect: Rect) {
    draw_rectangle(rect.x, rect.y, rect.w, rect.h, rgb(31, 34, 44));
    let tile = 18.0;
    for y in 0..(rect.h / tile).ceil() as usize {
        for x in 0..(rect.w / tile).ceil() as usize {
            if (x + y) % 2 == 0 {
                draw_rectangle(
                    rect.x + x as f32 * tile,
                    rect.y + y as f32 * tile,
                    tile,
                    tile,
                    rgb(43, 46, 57),
                );
            }
        }
    }
}

fn draw_centered_text(text: &str, rect: Rect, size: f32, color: Color) {
    let measured = measure_text(text, None, size as u16, 1.0);
    draw_text(
        text,
        rect.x + (rect.w - measured.width) * 0.5,
        rect.y + rect.h * 0.5,
        size,
        color,
    );
}

fn draw_panel(rect: Rect) {
    draw_rectangle(rect.x, rect.y, rect.w, rect.h, rgb(21, 23, 32));
    draw_rectangle_lines(rect.x, rect.y, rect.w, rect.h, 1.0, rgb(48, 52, 67));
}

fn section_title(text: &str, x: f32, y: f32) {
    draw_text(text, x, y, 11.0, rgb(181, 160, 255));
}
fn divider(x: f32, y: f32, width: f32) {
    draw_line(x, y, x + width, y, 1.0, rgb(48, 52, 67));
}

fn button(rect: Rect, label: &str, primary: bool, enabled: bool) -> bool {
    let mouse = mouse_position();
    let hovered = rect.contains(vec2(mouse.0, mouse.1));
    let clicked = enabled && hovered && is_mouse_button_pressed(MouseButton::Left);
    let fill = if !enabled {
        rgb(31, 33, 43)
    } else if primary {
        if hovered {
            rgb(201, 187, 255)
        } else {
            rgb(181, 160, 255)
        }
    } else if hovered {
        rgb(43, 46, 59)
    } else {
        rgb(32, 35, 48)
    };

    draw_rectangle(rect.x, rect.y, rect.w, rect.h, fill);
    draw_rectangle_lines(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        1.0,
        if hovered && enabled {
            rgb(181, 160, 255)
        } else {
            rgb(61, 66, 83)
        },
    );
    let text_color = if !enabled {
        rgb(107, 112, 129)
    } else if primary {
        rgb(23, 19, 34)
    } else {
        rgb(231, 232, 240)
    };
    draw_centered_text(label, rect, 13.0, text_color);
    clicked
}

fn lane_button(rect: Rect, lane: Lane, selected: bool) -> bool {
    let mouse = mouse_position();
    let hovered = rect.contains(vec2(mouse.0, mouse.1));
    let clicked = hovered && is_mouse_button_pressed(MouseButton::Left);
    let fill = if selected {
        rgb(47, 40, 65)
    } else if hovered {
        rgb(43, 46, 59)
    } else {
        rgb(32, 35, 48)
    };
    draw_rectangle(rect.x, rect.y, rect.w, rect.h, fill);
    draw_rectangle_lines(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        1.0,
        if selected || hovered {
            rgb(181, 160, 255)
        } else {
            rgb(61, 66, 83)
        },
    );
    draw_rectangle(rect.x + 9.0, rect.y + 10.0, 17.0, 17.0, lane.swatch());
    draw_text(
        lane.label(),
        rect.x + 33.0,
        rect.y + 24.0,
        11.0,
        rgb(231, 232, 240),
    );
    clicked
}

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba(r, g, b, 255)
}

fn truncate_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        format!(
            "{}...",
            text.chars()
                .take(max_chars.saturating_sub(3))
                .collect::<String>()
        )
    }
}

fn read_png(path: &Path) -> Result<MacroquadImage, String> {
    let metadata = fs::metadata(path).map_err(|e| format!("No se pudo leer el archivo: {e}"))?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err("El archivo supera el limite de 64 MB.".to_string());
    }

    let encoded = fs::read(path).map_err(|e| format!("No se pudo abrir el archivo: {e}"))?;
    let decoded = image::load_from_memory_with_format(&encoded, ImageFormat::Png)
        .map_err(|e| format!("PNG no valido o danado: {e}"))?;
    let (width, height) = (decoded.width(), decoded.height());

    if width == 0 || height == 0 {
        return Err("La imagen no tiene dimensiones validas.".to_string());
    }
    if width > u16::MAX as u32 || height > u16::MAX as u32 {
        return Err("Macroquad admite como maximo 65535 px por lado.".to_string());
    }
    if width as u64 * height as u64 > MAX_PIXELS {
        return Err("La imagen supera el limite de 40 megapixeles.".to_string());
    }

    Ok(MacroquadImage {
        bytes: decoded.to_rgba8().into_raw(),
        width: width as u16,
        height: height as u16,
    })
}

fn palette(mode: PaletteMode, lane: Lane) -> [[u8; 3]; 3] {
    match (mode, lane) {
        (PaletteMode::Normal, Lane::Purple) => [[194, 75, 153], [255, 255, 255], [60, 31, 86]],
        (PaletteMode::Normal, Lane::Blue) => [[0, 255, 255], [255, 255, 255], [21, 66, 183]],
        (PaletteMode::Normal, Lane::Green) => [[18, 250, 5], [255, 255, 255], [10, 68, 71]],
        (PaletteMode::Normal, Lane::Red) => [[249, 57, 63], [255, 255, 255], [101, 16, 56]],
        (PaletteMode::Pixel, Lane::Purple) => [[226, 118, 255], [255, 249, 255], [96, 0, 141]],
        (PaletteMode::Pixel, Lane::Blue) => [[61, 202, 255], [244, 255, 255], [0, 48, 96]],
        (PaletteMode::Pixel, Lane::Green) => [[113, 227, 0], [246, 255, 230], [0, 49, 0]],
        (PaletteMode::Pixel, Lane::Red) => [[255, 136, 78], [255, 250, 245], [108, 0, 0]],
    }
}

fn recolor_image(
    source: &MacroquadImage,
    mode: PaletteMode,
    lane: Lane,
    pixelate: bool,
) -> MacroquadImage {
    let colors = palette(mode, lane);
    let mut bytes = source.bytes.clone();
    let (width, height) = (source.width as usize, source.height as usize);
    let block_size = if pixelate { 6 } else { 1 };

    for y in 0..height {
        let sample_y = (y / block_size) * block_size;
        for x in 0..width {
            let sample_x = (x / block_size) * block_size;
            let source_index = (sample_y * width + sample_x) * 4;
            let target_index = (y * width + x) * 4;
            let r = source.bytes[source_index] as f64 / 255.0;
            let g = source.bytes[source_index + 1] as f64 / 255.0;
            let b = source.bytes[source_index + 2] as f64 / 255.0;

            for channel in 0..3 {
                let value = (r * colors[0][channel] as f64 / 255.0
                    + g * colors[1][channel] as f64 / 255.0
                    + b * colors[2][channel] as f64 / 255.0)
                    .min(1.0)
                    * 255.0;
                bytes[target_index + channel] = round_ties_even(value);
            }
            bytes[target_index + 3] = source.bytes[source_index + 3];
        }
    }

    MacroquadImage {
        bytes,
        width: source.width,
        height: source.height,
    }
}

fn round_ties_even(value: f64) -> u8 {
    let floor = value.floor();
    let fraction = value - floor;
    if (fraction - 0.5).abs() < 1e-10 {
        if (floor as u64) % 2 == 0 {
            floor as u8
        } else {
            (floor + 1.0) as u8
        }
    } else {
        value.round().clamp(0.0, 255.0) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_recolor_uses_the_template_channels_and_preserves_alpha() {
        let source = MacroquadImage {
            bytes: vec![255, 0, 0, 73],
            width: 1,
            height: 1,
        };

        let result = recolor_image(&source, PaletteMode::Normal, Lane::Purple, false);

        assert_eq!(&result.bytes[..3], &[194, 75, 153]);
        assert_eq!(result.bytes[3], 73);
    }

    #[test]
    fn pixel_blocks_sample_the_top_left_pixel() {
        let source = MacroquadImage {
            bytes: vec![255, 0, 0, 61, 0, 255, 0, 190],
            width: 2,
            height: 1,
        };

        let result = recolor_image(&source, PaletteMode::Normal, Lane::Purple, true);

        assert_eq!(&result.bytes[0..4], &[194, 75, 153, 61]);
        assert_eq!(&result.bytes[4..8], &[194, 75, 153, 61]);
    }

    #[test]
    fn byte_rounding_matches_javascript_clamped_array_ties_to_even() {
        assert_eq!(round_ties_even(2.5), 2);
        assert_eq!(round_ties_even(3.5), 4);
        assert_eq!(round_ties_even(2.6), 3);
    }
}
