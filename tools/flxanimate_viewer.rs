//! Standalone FlxAnimate atlas viewer for Rust Engine.
//! Uses the project's Macroquad, image, serde_json and rfd dependencies.
//! This tool is intentionally independent from the gameplay runtime.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use image::{ImageFormat, Rgba, RgbaImage, imageops};
use macroquad::{
    models::{Mesh, Vertex, draw_mesh},
    prelude::*,
};
use rfd::FileDialog;
use serde_json::Value;

const APP_TITLE: &str = "FlxAnimate Viewer";
const DEFAULT_FOLDER: &str =
    r"D:\claude-chatgpt\RustEngine-FNF\assets\images\resultScreen\results-bf\resultsEXCELLENT";
const MAX_RECURSION: usize = 24;
const MAX_JSON_BYTES: u64 = 128 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u64 = 64_000_000;
const BACKGROUND_A: Color = Color::new(0.153, 0.161, 0.192, 1.0);
const BACKGROUND_B: Color = Color::new(0.192, 0.200, 0.235, 1.0);

#[derive(Clone, Copy, Debug, Default)]
struct Affine {
    // x' = a*x + c*y + tx; y' = b*x + d*y + ty
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    tx: f32,
    ty: f32,
}

impl Affine {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    fn then(self, local: Self) -> Self {
        Self {
            a: self.a * local.a + self.c * local.b,
            b: self.b * local.a + self.d * local.b,
            c: self.a * local.c + self.c * local.d,
            d: self.b * local.c + self.d * local.d,
            tx: self.a * local.tx + self.c * local.ty + self.tx,
            ty: self.b * local.tx + self.d * local.ty + self.ty,
        }
    }

    fn corners(self, width: f32, height: f32) -> [[f32; 2]; 4] {
        [
            [self.tx, self.ty],
            [self.a * width + self.tx, self.b * width + self.ty],
            [
                self.a * width + self.c * height + self.tx,
                self.b * width + self.d * height + self.ty,
            ],
            [self.c * height + self.tx, self.d * height + self.ty],
        ]
    }

    fn scaled(self, scale: f32, offset_x: f32, offset_y: f32) -> Self {
        Self {
            a: self.a * scale,
            b: self.b * scale,
            c: self.c * scale,
            d: self.d * scale,
            tx: self.tx * scale + offset_x,
            ty: self.ty * scale + offset_y,
        }
    }
}

#[derive(Clone)]
struct Keyframe {
    start: usize,
    duration: usize,
    label: String,
    alpha: f32,
    elements: Vec<Value>,
    has_filters: bool,
    has_color_effect: bool,
}

struct TimelineLayer {
    name: String,
    visible: bool,
    has_mask: bool,
    keyframes: Vec<Keyframe>,
}

struct Timeline {
    layers: Vec<TimelineLayer>,
    frame_count: usize,
}

struct AtlasSprite {
    pixels: RgbaImage,
    texture: Texture2D,
}

struct FlxAnimateDocument {
    folder: PathBuf,
    symbols: HashMap<String, Timeline>,
    symbol_order: Vec<String>,
    sprites: HashMap<String, AtlasSprite>,
    root_name: String,
    stage_instance: Option<Value>,
    framerate: f32,
    atlas_count: usize,
    warnings: Vec<String>,
    layer_visibility: HashMap<(String, String), bool>,
}

#[derive(Clone)]
struct DrawCommand {
    sprite: String,
    transform: Affine,
    alpha: f32,
}

struct AppState {
    document: Option<FlxAnimateDocument>,
    current_symbol: String,
    current_frame: usize,
    playing: bool,
    accumulator: f32,
    speed: f32,
    zoom: f32,
    zoom_label: String,
    symbol_dropdown: bool,
    symbol_scroll: usize,
    layer_scroll: usize,
    warnings_open: bool,
    status: String,
    status_ok: bool,
    last_command_count: usize,
}

impl AppState {
    fn new() -> Self {
        Self {
            document: None,
            current_symbol: String::new(),
            current_frame: 0,
            playing: false,
            accumulator: 0.0,
            speed: 1.0,
            zoom: 1.0,
            zoom_label: "Ajustar".to_string(),
            symbol_dropdown: false,
            symbol_scroll: 0,
            layer_scroll: 0,
            warnings_open: false,
            status: "Abre una carpeta que contenga Animation.json y spritemap.".to_string(),
            status_ok: true,
            last_command_count: 0,
        }
    }

    fn set_status(&mut self, message: impl Into<String>, ok: bool) {
        self.status = message.into();
        self.status_ok = ok;
    }

    fn load_folder(&mut self, folder: PathBuf) {
        self.playing = false;
        self.set_status(format!("Cargando: {}", folder.display()), true);

        match FlxAnimateDocument::load(folder) {
            Ok(document) => {
                self.current_symbol = document.root_name.clone();
                self.current_frame = 0;
                self.zoom = 1.0;
                self.zoom_label = "Ajustar".to_string();
                let symbol_count = document.symbol_order.len();
                let sprite_count = document.sprites.len();
                let atlas_count = document.atlas_count;
                let fps = document.framerate;
                let warning_count = document.warnings.len();
                self.document = Some(document);

                let mut status = format!(
                    "Listo: {symbol_count} símbolos · {sprite_count} sprites · {atlas_count} atlas · {fps} FPS"
                );
                if warning_count > 0 {
                    status.push_str(&format!(" · {warning_count} aviso(s)"));
                }
                self.set_status(status, true);
                self.symbol_dropdown = false;
                self.symbol_scroll = 0;
                self.layer_scroll = 0;
            }
            Err(error) => {
                self.document = None;
                self.current_symbol.clear();
                self.current_frame = 0;
                self.set_status(format!("No se pudo abrir el atlas: {error}"), false);
            }
        }
    }

    fn frame_max(&self) -> usize {
        self.document
            .as_ref()
            .and_then(|doc| doc.symbols.get(&self.current_symbol))
            .map_or(0, |timeline| timeline.frame_count.saturating_sub(1))
    }

    fn seek(&mut self, frame: usize) {
        self.current_frame = frame.min(self.frame_max());
    }

    fn pause(&mut self) {
        self.playing = false;
        if self.document.is_some() {
            self.set_status("Pausado.", true);
        }
    }

    fn toggle_play(&mut self) {
        if self.document.is_none() {
            return;
        }
        if self.playing {
            self.pause();
        } else {
            if self.current_frame >= self.frame_max() {
                self.seek(0);
            }
            self.accumulator = 0.0;
            self.playing = true;
            self.set_status("Reproduciendo…", true);
        }
    }

    fn choose_symbol(&mut self, name: String) {
        if self
            .document
            .as_ref()
            .is_some_and(|doc| doc.symbols.contains_key(&name))
        {
            self.current_symbol = name;
            self.current_frame = 0;
            self.layer_scroll = 0;
            self.playing = false;
            self.symbol_dropdown = false;
            self.set_status("Símbolo seleccionado.", true);
        }
    }

    fn update_playback(&mut self, delta: f32) {
        if !self.playing {
            return;
        }

        let Some(document) = self.document.as_ref() else {
            self.playing = false;
            return;
        };
        let fps = document.framerate;
        self.accumulator += delta.clamp(0.0, 0.25) * fps * self.speed;
        let steps = self.accumulator.floor() as usize;
        if steps == 0 {
            return;
        }
        self.accumulator -= steps as f32;

        let frame_max = self.frame_max();
        let next_frame = self.current_frame.saturating_add(steps);
        if next_frame > frame_max {
            let mut looping = true;
            if self.current_symbol == document.root_name {
                if let Some(stage) = document.stage_instance.as_ref() {
                    let loop_code = string_field(stage, &["LP"]).unwrap_or("LP");
                    let loop_code = loop_code.strip_suffix('R').unwrap_or(loop_code);
                    looping = !matches!(
                        loop_code.to_ascii_uppercase().as_str(),
                        "PO" | "PLAYONCE" | "PLAY_ONCE" | "SF" | "SINGLEFRAME" | "SINGLE_FRAME"
                    );
                }
            }

            if looping {
                self.current_frame = next_frame % (frame_max + 1);
            } else {
                self.current_frame = frame_max;
                self.playing = false;
                self.set_status("Reproducción finalizada.", true);
            }
        } else {
            self.current_frame = next_frame;
        }
    }
}

impl FlxAnimateDocument {
    fn load(folder: PathBuf) -> Result<Self, String> {
        let folder = folder
            .canonicalize()
            .map_err(|error| format!("No existe la carpeta: {error}"))?;
        if !folder.is_dir() {
            return Err(format!("No es una carpeta: {}", folder.display()));
        }

        let animation_path = folder.join("Animation.json");
        if !animation_path.is_file() {
            return Err(
                "No encontré Animation.json. Selecciona la carpeta del atlas, no el JSON."
                    .to_string(),
            );
        }

        let animation = read_json(&animation_path)?;
        let an = field(&animation, &["AN", "ANIMATION"])
            .filter(|value| value.is_object())
            .ok_or_else(|| "Animation.json no contiene AN / ANIMATION.".to_string())?;
        let root_timeline_value = field(an, &["TL", "TIMELINE"]).ok_or_else(|| {
            "Animation.json no contiene la línea de tiempo principal.".to_string()
        })?;
        let root_timeline = parse_timeline(root_timeline_value)
            .ok_or_else(|| "La línea de tiempo principal está vacía o no es válida.".to_string())?;

        let mut warnings = Vec::new();
        let mut metadata = field(&animation, &["MD", "metadata"])
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()));
        let external_metadata_path = folder.join("metadata.json");
        if external_metadata_path.is_file() {
            match read_json(&external_metadata_path) {
                Ok(external) => merge_objects(&mut metadata, external),
                Err(error) => warnings.push(format!("No se pudo leer metadata.json: {error}")),
            }
        }

        let framerate = field(&metadata, &["FRT", "framerate"])
            .map(|value| as_f32(value, 24.0))
            .unwrap_or(24.0)
            .clamp(1.0, 240.0);

        let root_name = string_field(an, &["SN", "SYMBOL_name"])
            .unwrap_or("Main")
            .to_string();

        let mut symbols = HashMap::new();
        let mut symbol_order = Vec::new();
        symbols.insert(root_name.clone(), root_timeline);
        symbol_order.push(root_name.clone());

        let sd = field(&animation, &["SD", "SYMBOL_DICTIONARY"]).unwrap_or(&Value::Null);
        if let Some(entries) = field(sd, &["S", "Symbols"]) {
            for entry in values(entries) {
                if !entry.is_object() {
                    continue;
                }
                let Some(name) = string_field(entry, &["SN", "SYMBOL_name"]) else {
                    continue;
                };
                let Some(timeline_value) = field(entry, &["TL", "TIMELINE"]) else {
                    continue;
                };
                let Some(timeline) = parse_timeline(timeline_value) else {
                    continue;
                };
                if symbols.contains_key(name) {
                    warnings.push(format!("Símbolo duplicado: {name}"));
                    continue;
                }
                symbols.insert(name.to_string(), timeline);
                symbol_order.push(name.to_string());
            }
        }

        // Better Texture Atlas exports can put additional timelines in LIBRARY/*.json.
        let library_dir = folder.join("LIBRARY");
        if library_dir.is_dir() {
            let mut library_files = Vec::new();
            collect_json_files(&library_dir, &mut library_files, 0);
            library_files.sort_by_key(|path| {
                path.strip_prefix(&library_dir)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .to_ascii_lowercase()
            });
            for library_file in library_files {
                let relative_name = library_file
                    .strip_prefix(&library_dir)
                    .unwrap_or(&library_file)
                    .with_extension("")
                    .to_string_lossy()
                    .replace('\\', "/");
                match read_json(&library_file) {
                    Ok(data) => {
                        let timeline_value = field(&data, &["TL", "TIMELINE"]).unwrap_or(&data);
                        if field(timeline_value, &["L", "LAYERS"]).is_none() {
                            continue;
                        }
                        if let Some(timeline) = parse_timeline(timeline_value) {
                            if !symbols.contains_key(&relative_name) {
                                symbol_order.push(relative_name.clone());
                                symbols.insert(relative_name, timeline);
                            }
                        }
                    }
                    Err(error) => warnings.push(format!(
                        "No se pudo leer {}: {error}",
                        library_file.display()
                    )),
                }
            }
        }

        let stage = field(an, &["STI", "StageInstance"]);
        let stage_instance = stage
            .and_then(|value| field(value, &["SI", "SYMBOL_Instance"]))
            .filter(|value| value.is_object())
            .cloned();
        let mut resolved_root_name = stage_instance
            .as_ref()
            .and_then(|stage| string_field(stage, &["SN", "SYMBOL_name"]))
            .unwrap_or(&root_name)
            .to_string();
        if !symbols.contains_key(&resolved_root_name) {
            warnings.push(format!(
                "El símbolo inicial '{resolved_root_name}' no aparece en SD; se usará '{root_name}'."
            ));
            resolved_root_name = root_name;
        }

        let map_paths = find_spritemaps(&folder)?;
        let mut sprites = HashMap::new();
        let mut atlas_count = 0usize;

        for map_path in map_paths {
            match load_spritemap(&map_path, &mut sprites, &mut warnings) {
                Ok(loaded_atlas) => {
                    if loaded_atlas {
                        atlas_count += 1;
                    }
                }
                Err(error) => warnings.push(format!("{}: {error}", map_path.display())),
            }
        }

        if sprites.is_empty() {
            return Err("No se pudo cargar ningún sprite desde los spritemaps.".to_string());
        }

        let mut document = Self {
            folder,
            symbols,
            symbol_order,
            sprites,
            root_name: resolved_root_name,
            stage_instance,
            framerate,
            atlas_count,
            warnings,
            layer_visibility: HashMap::new(),
        };
        document.scan_advanced_features();
        Ok(document)
    }

    fn scan_advanced_features(&mut self) {
        let mut found = HashSet::new();
        for timeline in self.symbols.values() {
            for layer in &timeline.layers {
                if layer.has_mask {
                    found.insert("capas máscara/recorte (LT / Clpb)");
                }
                for frame in &layer.keyframes {
                    if frame.has_filters {
                        found.insert("filtros de fotograma");
                    }
                    if frame.has_color_effect {
                        found.insert("efectos de color distintos de alpha");
                    }
                    if !frame.elements.is_empty() {
                        for element in &frame.elements {
                            let instance = field(element, &["SI", "ASI"]).unwrap_or(&Value::Null);
                            if field(instance, &["F", "filters"]).is_some() {
                                found.insert("filtros de símbolo");
                            }
                            if let Some(blend) = string_field(instance, &["B", "blendMode"]) {
                                if !blend.is_empty()
                                    && !matches!(
                                        blend.to_ascii_uppercase().as_str(),
                                        "NORMAL" | "0"
                                    )
                                {
                                    found.insert("modos de mezcla");
                                }
                            }
                        }
                    }
                }
            }
        }
        for feature in found {
            self.warnings
                .push(format!("Este visor no replica todavía: {feature}."));
        }
    }

    fn frame_count(&self, symbol: &str) -> usize {
        self.symbols
            .get(symbol)
            .map_or(1, |timeline| timeline.frame_count.max(1))
    }

    fn layer_names(&self, symbol: &str) -> Vec<String> {
        self.symbols
            .get(symbol)
            .map(|timeline| {
                timeline
                    .layers
                    .iter()
                    .map(|layer| layer.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn labels_at(&self, symbol: &str, frame: usize) -> Vec<String> {
        let mut labels = Vec::new();
        if let Some(timeline) = self.symbols.get(symbol) {
            for layer in &timeline.layers {
                if let Some(keyframe) = keyframe_at(layer, frame) {
                    if !keyframe.label.is_empty() && !labels.contains(&keyframe.label) {
                        labels.push(keyframe.label.clone());
                    }
                }
            }
        }
        labels
    }

    fn collect_commands(&self, symbol: &str, frame: usize) -> Vec<DrawCommand> {
        let mut commands = Vec::new();
        let (root_matrix, root_alpha, root_frame) = if symbol == self.root_name {
            if let Some(stage) = self.stage_instance.as_ref() {
                (
                    matrix_from_instance(stage),
                    alpha_from_color(field(stage, &["C", "color"])),
                    instance_frame(stage, frame, self.frame_count(symbol)),
                )
            } else {
                (Affine::IDENTITY, 1.0, frame)
            }
        } else {
            (Affine::IDENTITY, 1.0, frame)
        };

        let mut stack = Vec::new();
        self.collect_symbol(
            symbol,
            root_frame,
            root_matrix,
            root_alpha,
            &mut commands,
            &mut stack,
            0,
        );
        commands
    }

    fn collect_symbol(
        &self,
        symbol_name: &str,
        frame_index: usize,
        parent_matrix: Affine,
        parent_alpha: f32,
        commands: &mut Vec<DrawCommand>,
        stack: &mut Vec<String>,
        depth: usize,
    ) {
        if depth > MAX_RECURSION || stack.iter().any(|name| name == symbol_name) {
            return;
        }
        let Some(timeline) = self.symbols.get(symbol_name) else {
            return;
        };

        stack.push(symbol_name.to_string());

        // Animate exports keep their layers back-to-front in reverse draw order.
        for (layer_index, layer) in timeline.layers.iter().enumerate().rev() {
            let visible = self
                .layer_visibility
                .get(&(symbol_name.to_string(), layer.name.clone()))
                .copied()
                .unwrap_or(layer.visible);
            if !visible {
                continue;
            }
            let Some(keyframe) = keyframe_at(layer, frame_index) else {
                continue;
            };
            let local_frame = frame_index.saturating_sub(keyframe.start);
            let alpha = parent_alpha * keyframe.alpha;

            for element in &keyframe.elements {
                self.collect_element(
                    element,
                    local_frame,
                    parent_matrix,
                    alpha,
                    commands,
                    stack,
                    depth + 1,
                );
            }

            let _ = layer_index;
        }

        stack.pop();
    }

    fn collect_element(
        &self,
        element: &Value,
        local_frame: usize,
        parent_matrix: Affine,
        parent_alpha: f32,
        commands: &mut Vec<DrawCommand>,
        stack: &mut Vec<String>,
        depth: usize,
    ) {
        if !element.is_object() || depth > MAX_RECURSION {
            return;
        }

        let symbol_instance = field(element, &["SI"]).filter(|value| value.is_object());
        let is_symbol = symbol_instance.is_some();
        let instance =
            symbol_instance.or_else(|| field(element, &["ASI"]).filter(|value| value.is_object()));
        let Some(instance) = instance else {
            return;
        };
        if !bool_field(instance, &["V", "visible"], true) {
            return;
        }

        let matrix = parent_matrix.then(matrix_from_instance(instance));
        let alpha = parent_alpha * alpha_from_color(field(instance, &["C", "color"]));

        if is_symbol {
            let bitmap_data = field(instance, &["bitmap"]);
            let bitmap_name = bitmap_data
                .and_then(|bitmap| string_field(bitmap, &["N", "name"]))
                .or_else(|| bitmap_data.and_then(value_name));
            if let Some(name) = bitmap_name.filter(|name| !name.is_empty()) {
                self.add_sprite(name, matrix, alpha, commands);
                return;
            }

            if let Some(child_name) = string_field(instance, &["SN", "SYMBOL_name"]) {
                if self.symbols.contains_key(child_name) {
                    let child_length = self.frame_count(child_name);
                    let child_frame = instance_frame(instance, local_frame, child_length);
                    self.collect_symbol(
                        child_name,
                        child_frame,
                        matrix,
                        alpha,
                        commands,
                        stack,
                        depth + 1,
                    );
                }
                return;
            }

            if let Some(name) = bitmap_data.and_then(value_name) {
                self.add_sprite(name, matrix, alpha, commands);
            }
        } else if let Some(name) =
            string_field(instance, &["N", "name"]).or_else(|| value_name(instance))
        {
            self.add_sprite(name, matrix, alpha, commands);
        }
    }

    fn add_sprite(&self, name: &str, matrix: Affine, alpha: f32, commands: &mut Vec<DrawCommand>) {
        if alpha <= 0.0 || !self.sprites.contains_key(name) {
            return;
        }
        commands.push(DrawCommand {
            sprite: name.to_string(),
            transform: matrix,
            alpha: alpha.clamp(0.0, 1.0),
        });
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("No se pudo leer {}: {error}", path.display()))?;
    if metadata.len() > MAX_JSON_BYTES {
        return Err(format!(
            "El JSON supera el límite de {} MB.",
            MAX_JSON_BYTES / 1024 / 1024
        ));
    }
    let raw = fs::read_to_string(path)
        .map_err(|error| format!("No se pudo abrir {}: {error}", path.display()))?;
    let raw = raw.trim_start_matches('\u{feff}');
    serde_json::from_str(raw)
        .map_err(|error| format!("JSON inválido en {}: {error}", path.display()))
}

fn merge_objects(base: &mut Value, extra: Value) {
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            base.insert(key.clone(), value.clone());
        }
    }
}

fn field<'a>(value: &'a Value, names: &[&str]) -> Option<&'a Value> {
    names.iter().find_map(|name| value.get(*name))
}

fn value_is_nonempty(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|number| number != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

fn values(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

fn as_f32(value: &Value, default: f32) -> f32 {
    let result = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<f64>().ok()))
        .unwrap_or(default as f64);
    if result.is_finite() {
        result as f32
    } else {
        default
    }
}

fn as_usize(value: &Value, default: usize) -> usize {
    value
        .as_u64()
        .map(|number| number.min(usize::MAX as u64) as usize)
        .or_else(|| value.as_str().and_then(|text| text.parse::<usize>().ok()))
        .unwrap_or(default)
}

fn string_field<'a>(value: &'a Value, names: &[&str]) -> Option<&'a str> {
    field(value, names).and_then(value_to_str)
}

fn value_to_str(value: &Value) -> Option<&str> {
    value.as_str()
}

fn value_name(value: &Value) -> Option<&str> {
    value.as_str()
}

fn bool_field(value: &Value, names: &[&str], default: bool) -> bool {
    field(value, names)
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

fn matrix_from_instance(instance: &Value) -> Affine {
    let mx = field(instance, &["MX"]);
    let m3d = field(instance, &["M3D"]);
    let mut result = if let Some(values) = mx
        .and_then(Value::as_array)
        .filter(|values| values.len() >= 6)
    {
        Affine {
            a: as_f32(&values[0], 1.0),
            b: as_f32(&values[1], 0.0),
            c: as_f32(&values[2], 0.0),
            d: as_f32(&values[3], 1.0),
            tx: as_f32(&values[4], 0.0),
            ty: as_f32(&values[5], 0.0),
        }
    } else if let Some(values) = m3d
        .and_then(Value::as_array)
        .filter(|values| values.len() >= 14)
    {
        Affine {
            a: as_f32(&values[0], 1.0),
            b: as_f32(&values[1], 0.0),
            c: as_f32(&values[4], 0.0),
            d: as_f32(&values[5], 1.0),
            tx: as_f32(&values[12], 0.0),
            ty: as_f32(&values[13], 0.0),
        }
    } else if let Some(matrix) = m3d.filter(|value| value.is_object()) {
        Affine {
            a: field(matrix, &["m00"]).map_or(1.0, |value| as_f32(value, 1.0)),
            b: field(matrix, &["m01"]).map_or(0.0, |value| as_f32(value, 0.0)),
            c: field(matrix, &["m10"]).map_or(0.0, |value| as_f32(value, 0.0)),
            d: field(matrix, &["m11"]).map_or(1.0, |value| as_f32(value, 1.0)),
            tx: field(matrix, &["m30"]).map_or(0.0, |value| as_f32(value, 0.0)),
            ty: field(matrix, &["m31"]).map_or(0.0, |value| as_f32(value, 0.0)),
        }
    } else {
        Affine::IDENTITY
    };

    let pos = field(instance, &["bitmap"])
        .and_then(|bitmap| field(bitmap, &["POS"]))
        .or_else(|| field(instance, &["POS"]));
    if let Some(pos) = pos {
        result.tx += field(pos, &["x"]).map_or(0.0, |value| as_f32(value, 0.0));
        result.ty += field(pos, &["y"]).map_or(0.0, |value| as_f32(value, 0.0));
    }
    result
}

fn alpha_from_color(color_data: Option<&Value>) -> f32 {
    let Some(color) = color_data.filter(|value| value.is_object()) else {
        return 1.0;
    };
    let mode = string_field(color, &["M"])
        .unwrap_or("")
        .to_ascii_uppercase();
    let alpha = field(color, &["AM"]).or_else(|| {
        if matches!(mode.as_str(), "ALPHA" | "A") {
            field(color, &["A"])
        } else {
            None
        }
    });
    alpha.map_or(1.0, |value| as_f32(value, 1.0).clamp(0.0, 1.0))
}

fn parse_timeline(value: &Value) -> Option<Timeline> {
    let layers_value = field(value, &["L", "LAYERS"])?;
    let mut layers = Vec::new();
    let mut frame_count = 1usize;

    for (layer_index, layer_value) in values(layers_value).into_iter().enumerate() {
        if !layer_value.is_object() {
            continue;
        }
        let name = string_field(layer_value, &["LN", "Layer_name"])
            .map(str::to_string)
            .unwrap_or_else(|| format!("Layer {}", layer_index + 1));
        let visible = bool_field(layer_value, &["visible", "V"], true);
        let has_mask = ["LT", "Layer_type", "Clpb", "Clipped_by"]
            .iter()
            .any(|name| field(layer_value, &[*name]).is_some_and(|value| !value.is_null()));
        let frames_value = field(layer_value, &["FR", "Frames"]);
        let mut keyframes = Vec::new();

        if let Some(frames_value) = frames_value {
            for frame_value in values(frames_value) {
                if !frame_value.is_object() {
                    continue;
                }
                let start =
                    field(frame_value, &["I", "index"]).map_or(0, |value| as_usize(value, 0));
                let duration = field(frame_value, &["DU", "duration"])
                    .map_or(1, |value| as_usize(value, 1))
                    .max(1);
                frame_count = frame_count.max(start.saturating_add(duration));
                let label = string_field(frame_value, &["N", "name"])
                    .unwrap_or("")
                    .to_string();
                let alpha = alpha_from_color(field(frame_value, &["C", "color"]));
                let has_filters =
                    field(frame_value, &["F", "filters"]).is_some_and(value_is_nonempty);
                let has_color_effect = field(frame_value, &["C", "color"]).is_some_and(|color| {
                    let mode = string_field(color, &["M"])
                        .unwrap_or("")
                        .to_ascii_uppercase();
                    !mode.is_empty() && !matches!(mode.as_str(), "CA" | "ALPHA" | "A")
                });
                let elements = field(frame_value, &["E", "elements"])
                    .map(values)
                    .unwrap_or_default()
                    .into_iter()
                    .cloned()
                    .collect();

                keyframes.push(Keyframe {
                    start,
                    duration,
                    label,
                    alpha,
                    elements,
                    has_filters,
                    has_color_effect,
                });
            }
        }

        keyframes.sort_by_key(|keyframe| keyframe.start);
        layers.push(TimelineLayer {
            name,
            visible,
            has_mask,
            keyframes,
        });
    }

    Some(Timeline {
        layers,
        frame_count: frame_count.max(1),
    })
}

fn keyframe_at(layer: &TimelineLayer, frame_index: usize) -> Option<&Keyframe> {
    layer.keyframes.iter().rev().find(|keyframe| {
        frame_index >= keyframe.start
            && frame_index < keyframe.start.saturating_add(keyframe.duration)
    })
}

fn instance_frame(instance: &Value, local_frame: usize, symbol_length: usize) -> usize {
    let symbol_length = symbol_length.max(1);
    let first = field(instance, &["FF"]).map_or(0, |value| as_usize(value, 0));
    let loop_code = string_field(instance, &["LP"])
        .unwrap_or("LP")
        .to_ascii_uppercase();
    let reverse = loop_code.ends_with('R');
    let loop_code = loop_code.strip_suffix('R').unwrap_or(&loop_code);
    let single = matches!(loop_code, "SF" | "SINGLEFRAME" | "SINGLE_FRAME");
    let play_once = matches!(loop_code, "PO" | "PLAYONCE" | "PLAY_ONCE");

    let mut index = if single || symbol_length <= 1 {
        first
    } else {
        let step = first.saturating_add(local_frame);
        if play_once {
            step.min(symbol_length - 1)
        } else {
            step % symbol_length
        }
    };

    if reverse {
        index = (symbol_length - 1) - (index % symbol_length);
    }
    index
}

fn collect_json_files(folder: &Path, output: &mut Vec<PathBuf>, depth: usize) {
    if depth > 24 || output.len() > 20_000 {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_json_files(&path, output, depth + 1);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        {
            output.push(path);
        }
    }
}

fn find_spritemaps(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = fs::read_dir(folder)
        .map_err(|error| format!("No se pudo leer la carpeta: {error}"))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            if !path.is_file() {
                return false;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                return false;
            };
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                && stem.to_ascii_lowercase().starts_with("spritemap")
        })
        .collect::<Vec<_>>();

    paths.sort_by_key(|path| {
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let suffix = stem.trim_start_matches("spritemap");
        if suffix.is_empty() {
            (0usize, 0usize, stem)
        } else {
            (1usize, suffix.parse::<usize>().unwrap_or(usize::MAX), stem)
        }
    });

    if paths.is_empty() {
        return Err("No encontré spritemap.json ni spritemap1.json.".to_string());
    }
    Ok(paths)
}

fn load_spritemap(
    json_path: &Path,
    sprites: &mut HashMap<String, AtlasSprite>,
    warnings: &mut Vec<String>,
) -> Result<bool, String> {
    let data = read_json(json_path)?;
    let metadata = field(&data, &["meta", "META"]).unwrap_or(&Value::Null);
    let image_name = string_field(metadata, &["image"]).unwrap_or("");
    let mut candidates = Vec::new();

    if !image_name.is_empty() {
        candidates.push(
            json_path
                .parent()
                .unwrap_or(Path::new("."))
                .join(image_name),
        );
    }
    candidates.push(json_path.with_extension("png"));
    candidates.push(json_path.parent().unwrap_or(Path::new(".")).join(format!(
                "{}.png",
                json_path.file_stem().and_then(|value| value.to_str()).unwrap_or("")
            )));

    let Some(image_path) = candidates.into_iter().find(|path| path.is_file()) else {
        warnings.push(format!(
            "No se encontró la imagen del atlas para {}.",
            json_path.file_name().unwrap_or_default().to_string_lossy()
        ));
        return Ok(false);
    };

    let metadata =
        fs::metadata(&image_path).map_err(|error| format!("No se pudo leer el PNG: {error}"))?;
    if metadata.len() > MAX_IMAGE_BYTES {
        return Err("El PNG supera el límite de 128 MB.".to_string());
    }
    let encoded = fs::read(&image_path).map_err(|error| error.to_string())?;
    let atlas = image::load_from_memory_with_format(&encoded, ImageFormat::Png)
        .map_err(|error| format!("PNG inválido: {error}"))?
        .to_rgba8();
    let (atlas_width, atlas_height) = atlas.dimensions();

    if atlas_width == 0
        || atlas_height == 0
        || atlas_width as u64 * atlas_height as u64 > MAX_IMAGE_PIXELS
    {
        return Err("El atlas supera el límite de 64 megapíxeles.".to_string());
    }

    let sprite_entries = field(atlas_data(&data), &["SPRITES"]).unwrap_or(&Value::Null);
    let mut loaded = 0usize;

    for entry in values(sprite_entries) {
        let sprite = field(entry, &["SPRITE"]).unwrap_or(entry);
        if !sprite.is_object() {
            continue;
        }
        let Some(name) = string_field(sprite, &["name"]) else {
            continue;
        };
        let x = field(sprite, &["x"]).map_or(0, |value| as_usize(value, 0));
        let y = field(sprite, &["y"]).map_or(0, |value| as_usize(value, 0));
        let width = field(sprite, &["w"]).map_or(0, |value| as_usize(value, 0));
        let height = field(sprite, &["h"]).map_or(0, |value| as_usize(value, 0));

        if width == 0 || height == 0 {
            continue;
        }
        if x.saturating_add(width) > atlas_width as usize
            || y.saturating_add(height) > atlas_height as usize
        {
            warnings.push(format!("Rectángulo fuera del atlas: {name}"));
            continue;
        }

        let mut pixels =
            imageops::crop_imm(&atlas, x as u32, y as u32, width as u32, height as u32).to_image();

        if bool_field(sprite, &["rotated"], false) {
            pixels = imageops::rotate90(&pixels);
        }

        let sprite_width = pixels.width();
        let sprite_height = pixels.height();
        if sprite_width > u16::MAX as u32 || sprite_height > u16::MAX as u32 {
            warnings.push(format!("Sprite demasiado grande: {name}"));
            continue;
        }
        let texture =
            Texture2D::from_rgba8(sprite_width as u16, sprite_height as u16, pixels.as_raw());
        texture.set_filter(FilterMode::Linear);

        sprites.insert(name.to_string(), AtlasSprite { pixels, texture });
        loaded += 1;
    }

    if loaded == 0 {
        warnings.push(format!(
            "{} no contiene sprites válidos.",
            json_path.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    Ok(loaded > 0)
}

fn atlas_data(data: &Value) -> &Value {
    field(data, &["ATLAS"]).unwrap_or(&Value::Null)
}

fn compute_fit(
    document: &FlxAnimateDocument,
    commands: &[DrawCommand],
    width: f32,
    height: f32,
    zoom: f32,
) -> Option<(f32, f32, f32)> {
    if commands.is_empty() {
        return None;
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for command in commands {
        let Some(sprite) = document.sprites.get(&command.sprite) else {
            continue;
        };
        let corners = command
            .transform
            .corners(sprite.pixels.width() as f32, sprite.pixels.height() as f32);
        for point in corners {
            min_x = min_x.min(point[0]);
            min_y = min_y.min(point[1]);
            max_x = max_x.max(point[0]);
            max_y = max_y.max(point[1]);
        }
    }

    if !min_x.is_finite() || !max_x.is_finite() {
        return None;
    }

    let content_width = (max_x - min_x).max(1.0);
    let content_height = (max_y - min_y).max(1.0);
    let margin = 32.0;
    let fit =
        ((width - margin * 2.0) / content_width).min((height - margin * 2.0) / content_height);
    let scale = (fit * zoom.clamp(0.1, 5.0)).clamp(0.02, 12.0);
    let offset_x = (width - content_width * scale) * 0.5 - min_x * scale;
    let offset_y = (height - content_height * scale) * 0.5 - min_y * scale;
    Some((scale, offset_x, offset_y))
}

fn draw_flx_frame(
    document: &FlxAnimateDocument,
    commands: &[DrawCommand],
    viewport: Rect,
    zoom: f32,
) -> usize {
    draw_checkerboard(viewport);
    let Some((scale, offset_x, offset_y)) =
        compute_fit(document, commands, viewport.w, viewport.h, zoom)
    else {
        draw_centered_text(
            "No hay sprites visibles en este fotograma",
            Rect::new(viewport.x, viewport.y, viewport.w, viewport.h),
            15.0,
            rgb(220, 222, 232),
        );
        return 0;
    };

    let mut rendered = 0usize;
    for command in commands {
        let Some(sprite) = document.sprites.get(&command.sprite) else {
            continue;
        };
        let transform =
            command
                .transform
                .scaled(scale, viewport.x + offset_x, viewport.y + offset_y);
        let points = transform.corners(sprite.pixels.width() as f32, sprite.pixels.height() as f32);

        let vertices = vec![
            Vertex::new(
                points[0][0],
                points[0][1],
                0.0,
                0.0,
                0.0,
                Color::new(1.0, 1.0, 1.0, command.alpha),
            ),
            Vertex::new(
                points[1][0],
                points[1][1],
                0.0,
                1.0,
                0.0,
                Color::new(1.0, 1.0, 1.0, command.alpha),
            ),
            Vertex::new(
                points[2][0],
                points[2][1],
                0.0,
                1.0,
                1.0,
                Color::new(1.0, 1.0, 1.0, command.alpha),
            ),
            Vertex::new(
                points[3][0],
                points[3][1],
                0.0,
                0.0,
                1.0,
                Color::new(1.0, 1.0, 1.0, command.alpha),
            ),
        ];
        let mesh = Mesh {
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
            texture: Some(sprite.texture.clone()),
        };
        draw_mesh(&mesh);
        rendered += 1;
    }

    rendered
}

fn render_to_image(
    document: &FlxAnimateDocument,
    commands: &[DrawCommand],
    width: u32,
    height: u32,
    zoom: f32,
) -> RgbaImage {
    let mut output = checkerboard_image(width, height);
    let Some((scale, offset_x, offset_y)) =
        compute_fit(document, commands, width as f32, height as f32, zoom)
    else {
        return output;
    };

    for command in commands {
        let Some(sprite) = document.sprites.get(&command.sprite) else {
            continue;
        };
        let transform = command.transform.scaled(scale, offset_x, offset_y);
        rasterize_sprite(&mut output, &sprite.pixels, transform, command.alpha);
    }
    output
}

fn rasterize_sprite(target: &mut RgbaImage, source: &RgbaImage, matrix: Affine, alpha: f32) {
    let determinant = matrix.a * matrix.d - matrix.b * matrix.c;
    if determinant.abs() < 1e-10 || alpha <= 0.0 {
        return;
    }

    let corners = matrix.corners(source.width() as f32, source.height() as f32);
    let min_x = corners
        .iter()
        .map(|point| point[0])
        .fold(f32::INFINITY, f32::min);
    let min_y = corners
        .iter()
        .map(|point| point[1])
        .fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|point| point[0])
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners
        .iter()
        .map(|point| point[1])
        .fold(f32::NEG_INFINITY, f32::max);

    let left = min_x.floor().max(0.0) as u32;
    let top = min_y.floor().max(0.0) as u32;
    let right = max_x.ceil().min(target.width() as f32) as u32;
    let bottom = max_y.ceil().min(target.height() as f32) as u32;

    let inverse_a = matrix.d / determinant;
    let inverse_b = -matrix.b / determinant;
    let inverse_c = -matrix.c / determinant;
    let inverse_d = matrix.a / determinant;

    for y in top..bottom {
        for x in left..right {
            let dx = x as f32 + 0.5 - matrix.tx;
            let dy = y as f32 + 0.5 - matrix.ty;
            let source_x = inverse_a * dx + inverse_c * dy;
            let source_y = inverse_b * dx + inverse_d * dy;
            if source_x < 0.0
                || source_y < 0.0
                || source_x >= source.width() as f32
                || source_y >= source.height() as f32
            {
                continue;
            }

            let Some(pixel) = sample_bilinear(source, source_x, source_y) else {
                continue;
            };
            blend_pixel(target.get_pixel_mut(x, y), pixel, alpha);
        }
    }
}

fn sample_bilinear(image: &RgbaImage, x: f32, y: f32) -> Option<Rgba<u8>> {
    if image.width() == 0 || image.height() == 0 {
        return None;
    }
    let x = (x - 0.5).clamp(0.0, image.width().saturating_sub(1) as f32);
    let y = (y - 0.5).clamp(0.0, image.height().saturating_sub(1) as f32);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(image.width() - 1);
    let y1 = (y0 + 1).min(image.height() - 1);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let p00 = image.get_pixel(x0, y0).0;
    let p10 = image.get_pixel(x1, y0).0;
    let p01 = image.get_pixel(x0, y1).0;
    let p11 = image.get_pixel(x1, y1).0;
    let mut out = [0u8; 4];

    for channel in 0..4 {
        let top = p00[channel] as f32 * (1.0 - tx) + p10[channel] as f32 * tx;
        let bottom = p01[channel] as f32 * (1.0 - tx) + p11[channel] as f32 * tx;
        out[channel] = (top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8;
    }
    Some(Rgba(out))
}

fn blend_pixel(destination: &mut Rgba<u8>, source: Rgba<u8>, multiplier: f32) {
    let source_alpha = source[3] as f32 / 255.0 * multiplier.clamp(0.0, 1.0);
    if source_alpha <= 0.0 {
        return;
    }
    let destination_alpha = destination[3] as f32 / 255.0;
    let output_alpha = source_alpha + destination_alpha * (1.0 - source_alpha);
    if output_alpha <= 0.0 {
        return;
    }
    for channel in 0..3 {
        let source_value = source[channel] as f32 / 255.0;
        let destination_value = destination[channel] as f32 / 255.0;
        let output = (source_value * source_alpha
            + destination_value * destination_alpha * (1.0 - source_alpha))
            / output_alpha;
        destination[channel] = (output * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    destination[3] = (output_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn checkerboard_image(width: u32, height: u32) -> RgbaImage {
    let mut image = RgbaImage::from_pixel(width.max(1), height.max(1), Rgba([39, 41, 49, 255]));
    let tile = 18u32;
    for y in (0..height).step_by(tile as usize) {
        for x in (0..width).step_by(tile as usize) {
            if ((x / tile) + (y / tile)) % 2 == 1 {
                for py in y..(y + tile).min(height) {
                    for px in x..(x + tile).min(width) {
                        image.put_pixel(px, py, Rgba([49, 51, 60, 255]));
                    }
                }
            }
        }
    }
    image
}

fn checker_color(alternate: bool) -> Color {
    if alternate {
        BACKGROUND_B
    } else {
        BACKGROUND_A
    }
}

fn draw_checkerboard(rect: Rect) {
    draw_rectangle(rect.x, rect.y, rect.w, rect.h, BACKGROUND_A);
    let tile = 18.0;
    let columns = (rect.w / tile).ceil() as usize;
    let rows = (rect.h / tile).ceil() as usize;
    for y in 0..rows {
        for x in 0..columns {
            if (x + y) % 2 == 1 {
                draw_rectangle(
                    rect.x + x as f32 * tile,
                    rect.y + y as f32 * tile,
                    tile,
                    tile,
                    checker_color(true),
                );
            }
        }
    }
}

fn update_and_draw(app: &mut AppState) {
    let screen_w = screen_width();
    let screen_h = screen_height();
    let margin = 22.0;
    draw_header(screen_w);

    let toolbar_y = 112.0;
    draw_toolbar(app, toolbar_y, screen_w);

    let footer_y = screen_h - 88.0;
    let body_y = 164.0;
    let body_h = (footer_y - body_y - 12.0).max(230.0);
    let sidebar_w = 292.0_f32.min((screen_w - 100.0).max(235.0));
    let sidebar = Rect::new(margin, body_y, sidebar_w, body_h);
    let preview = Rect::new(
        sidebar.x + sidebar.w + 14.0,
        body_y,
        (screen_w - sidebar.x - sidebar.w - 14.0 - margin).max(220.0),
        body_h,
    );

    draw_sidebar(app, sidebar);
    draw_preview(app, preview);
    draw_timeline(app, footer_y, screen_w);
    draw_status(app, screen_w, screen_h);
}

fn draw_header(screen_w: f32) {
    draw_text(
        "RUST ENGINE  /  TOOLS",
        24.0,
        27.0,
        12.0,
        rgb(181, 160, 255),
    );
    draw_text("FlxAnimate Viewer", 23.0, 68.0, 34.0, rgb(244, 244, 250));
    draw_text(
        "Visor independiente de atlas, símbolos, capas y animaciones.",
        25.0,
        94.0,
        14.0,
        rgb(156, 163, 181),
    );

    let badge = Rect::new(screen_w - 204.0, 35.0, 180.0, 30.0);
    draw_rectangle(badge.x, badge.y, badge.w, badge.h, rgb(23, 39, 35));
    draw_rectangle_lines(badge.x, badge.y, badge.w, badge.h, 1.0, rgb(57, 103, 82));
    draw_centered_text("LOCAL · SIN SUBIDAS", badge, 11.0, rgb(131, 223, 177));
}

fn draw_toolbar(app: &mut AppState, y: f32, screen_w: f32) {
    let mut x = 22.0;
    let button_h = 36.0;
    if button(
        Rect::new(x, y, 112.0, button_h),
        "Abrir carpeta",
        true,
        true,
    ) {
        #[cfg(not(target_os = "android"))]
        if let Some(folder) = FileDialog::new()
            .set_title("Seleccionar carpeta del atlas FlxAnimate")
            .pick_folder()
        {
            app.load_folder(folder);
        }
        #[cfg(target_os = "android")]
        app.set_status(
            "El selector de carpetas no está disponible en Android.",
            false,
        );
    }
    x += 120.0;

    if button(
        Rect::new(x, y, 76.0, button_h),
        if app.playing { "Pausar" } else { "Reproducir" },
        true,
        app.document.is_some(),
    ) {
        app.toggle_play();
    }
    x += 82.0;

    for (label, target) in [("|◀", 0usize), ("◀", 1), ("▶", 2), ("▶|", 3)] {
        if button(
            Rect::new(x, y, 38.0, button_h),
            label,
            false,
            app.document.is_some(),
        ) {
            match target {
                0 => {
                    app.pause();
                    app.seek(0);
                }
                1 => {
                    app.pause();
                    app.seek(app.current_frame.saturating_sub(1));
                }
                2 => {
                    app.pause();
                    app.seek(app.current_frame.saturating_add(1));
                }
                _ => {
                    app.pause();
                    app.seek(app.frame_max());
                }
            }
        }
        x += 42.0;
    }

    if button(
        Rect::new(x + 8.0, y, 82.0, button_h),
        &format!("{}x", app.speed),
        false,
        true,
    ) {
        app.speed = match app.speed {
            0.25 => 0.5,
            0.5 => 1.0,
            1.0 => 1.5,
            1.5 => 2.0,
            2.0 => 4.0,
            _ => 0.25,
        };
    }
    x += 100.0;

    if button(
        Rect::new(x, y, 86.0, button_h),
        &app.zoom_label,
        false,
        true,
    ) {
        let (label, zoom) = match app.zoom_label.as_str() {
            "Ajustar" => ("75%", 0.75),
            "75%" => ("100%", 1.0),
            "100%" => ("125%", 1.25),
            "125%" => ("150%", 1.5),
            "150%" => ("200%", 2.0),
            _ => ("Ajustar", 1.0),
        };
        app.zoom_label = label.to_string();
        app.zoom = zoom;
    }

    let export_rect = Rect::new(screen_w - 146.0, y, 124.0, button_h);
    if button(export_rect, "Guardar PNG", false, app.document.is_some()) {
        export_current_frame(app);
    }
}

fn draw_sidebar(app: &mut AppState, panel: Rect) {
    draw_panel(panel);
    let left = panel.x + 14.0;
    let width = panel.w - 28.0;
    let mut y = panel.y + 25.0;

    section_title("SÍMBOLO / ANIMACIÓN", left, y);
    y += 13.0;
    let selected = if app.current_symbol.is_empty() {
        "Ningún atlas cargado"
    } else {
        &app.current_symbol
    };
    if button(
        Rect::new(left, y, width, 34.0),
        &truncate_text(selected, 33),
        false,
        app.document.is_some(),
    ) {
        app.symbol_dropdown = !app.symbol_dropdown;
    }
    y += 43.0;

    if app.symbol_dropdown {
        let list_rect = Rect::new(left, y, width, 130.0);
        draw_rectangle(
            list_rect.x,
            list_rect.y,
            list_rect.w,
            list_rect.h,
            rgb(15, 17, 24),
        );
        draw_rectangle_lines(
            list_rect.x,
            list_rect.y,
            list_rect.w,
            list_rect.h,
            1.0,
            rgb(77, 70, 105),
        );
        if let Some(document) = app.document.as_ref() {
            let visible_rows = 5usize;
            let max_scroll = document.symbol_order.len().saturating_sub(visible_rows);
            app.symbol_scroll = app.symbol_scroll.min(max_scroll);
            for row in 0..visible_rows {
                let index = app.symbol_scroll + row;
                let Some(name) = document.symbol_order.get(index) else {
                    break;
                };
                let row_rect = Rect::new(
                    list_rect.x + 4.0,
                    list_rect.y + 4.0 + row as f32 * 24.0,
                    list_rect.w - 8.0,
                    22.0,
                );
                let mouse = mouse_position();
                let hovered = row_rect.contains(vec2(mouse.0, mouse.1));
                if name == &app.current_symbol {
                    draw_rectangle(
                        row_rect.x,
                        row_rect.y,
                        row_rect.w,
                        row_rect.h,
                        rgb(48, 40, 68),
                    );
                } else if hovered {
                    draw_rectangle(
                        row_rect.x,
                        row_rect.y,
                        row_rect.w,
                        row_rect.h,
                        rgb(37, 40, 52),
                    );
                }
                draw_text(
                    &truncate_text(name, 34),
                    row_rect.x + 6.0,
                    row_rect.y + 15.0,
                    11.0,
                    rgb(220, 222, 232),
                );
                if hovered && is_mouse_button_pressed(MouseButton::Left) {
                    app.choose_symbol(name.clone());
                    break;
                }
            }
        }
        let (_wheel_x, wheel_y) = mouse_wheel();
        let mouse = mouse_position();
        if list_rect.contains(vec2(mouse.0, mouse.1)) && wheel_y.abs() > 0.0 {
            app.symbol_scroll = if wheel_y < 0.0 {
                app.symbol_scroll.saturating_add(1)
            } else {
                app.symbol_scroll.saturating_sub(1)
            };
        }
        y += 137.0;
    }

    divider(left, y, width);
    y += 20.0;
    section_title("CAPAS", left, y);
    y += 15.0;

    let layer_area = Rect::new(left, y, width, (panel.y + panel.h - y - 108.0).max(34.0));
    draw_rectangle(
        layer_area.x,
        layer_area.y,
        layer_area.w,
        layer_area.h,
        rgb(17, 19, 27),
    );
    let mut layer_toggle: Option<(String, bool)> = None;
    if let Some(document) = app.document.as_ref() {
        let names = document.layer_names(&app.current_symbol);
        let visible_rows = (layer_area.h / 25.0).floor().max(1.0) as usize;
        let max_scroll = names.len().saturating_sub(visible_rows);
        app.layer_scroll = app.layer_scroll.min(max_scroll);
        for row in 0..visible_rows {
            let index = app.layer_scroll + row;
            let Some(name) = names.get(index) else {
                break;
            };
            let visible = document
                .layer_visibility
                .get(&(app.current_symbol.clone(), name.clone()))
                .copied()
                .unwrap_or_else(|| {
                    document.symbols[&app.current_symbol]
                        .layers
                        .iter()
                        .find(|layer| layer.name == *name)
                        .map_or(true, |layer| layer.visible)
                });
            let checkbox = Rect::new(
                layer_area.x + 7.0,
                layer_area.y + 5.0 + row as f32 * 25.0,
                15.0,
                15.0,
            );
            draw_rectangle(
                checkbox.x,
                checkbox.y,
                checkbox.w,
                checkbox.h,
                if visible {
                    rgb(75, 62, 106)
                } else {
                    rgb(31, 34, 44)
                },
            );
            draw_rectangle_lines(
                checkbox.x,
                checkbox.y,
                checkbox.w,
                checkbox.h,
                1.0,
                rgb(91, 84, 119),
            );
            if visible {
                draw_text("✓", checkbox.x + 2.0, checkbox.y + 12.0, 12.0, WHITE);
            }
            draw_text(
                &truncate_text(name, 30),
                checkbox.x + 23.0,
                checkbox.y + 12.0,
                10.5,
                rgb(205, 207, 218),
            );
            let mouse = mouse_position();
            let row_rect = Rect::new(
                layer_area.x,
                layer_area.y + row as f32 * 25.0,
                layer_area.w,
                24.0,
            );
            if row_rect.contains(vec2(mouse.0, mouse.1))
                && is_mouse_button_pressed(MouseButton::Left)
            {
                layer_toggle = Some((name.clone(), !visible));
            }
        }
        let (_wheel_x, wheel_y) = mouse_wheel();
        let mouse = mouse_position();
        if layer_area.contains(vec2(mouse.0, mouse.1)) && wheel_y.abs() > 0.0 {
            app.layer_scroll = if wheel_y < 0.0 {
                app.layer_scroll.saturating_add(1)
            } else {
                app.layer_scroll.saturating_sub(1)
            };
        }
    } else {
        draw_centered_text(
            "Carga un atlas para ver las capas.",
            layer_area,
            11.0,
            rgb(130, 136, 151),
        );
    }

    if let Some((name, visible)) = layer_toggle {
        if let Some(document) = app.document.as_mut() {
            document
                .layer_visibility
                .insert((app.current_symbol.clone(), name), visible);
        }
    }

    let info_y = panel.y + panel.h - 92.0;
    divider(left, info_y - 10.0, width);
    if let Some(document) = app.document.as_ref() {
        let count = document.frame_count(&app.current_symbol);
        let layer_count = document.layer_names(&app.current_symbol).len();
        draw_text(
            &format!(
                "FPS: {}   ·   Fotogramas: {count}\nCapas: {layer_count}   ·   Sprites: {}",
                document.framerate,
                document.sprites.len()
            ),
            left,
            info_y + 8.0,
            10.5,
            rgb(156, 163, 181),
        );
        if !document.warnings.is_empty() {
            let warning_rect = Rect::new(left, panel.y + panel.h - 28.0, width, 20.0);
            let mouse = mouse_position();
            let hovered = warning_rect.contains(vec2(mouse.0, mouse.1));
            draw_text(
                &format!(
                    "⚠ {} aviso(s)  ·  {}",
                    document.warnings.len(),
                    if app.warnings_open { "ocultar" } else { "ver" }
                ),
                left,
                warning_rect.y + 14.0,
                10.0,
                if hovered {
                    rgb(255, 205, 130)
                } else {
                    rgb(221, 177, 115)
                },
            );
            if hovered && is_mouse_button_pressed(MouseButton::Left) {
                app.warnings_open = !app.warnings_open;
            }
        }
    } else {
        draw_text(
            "FPS: —   ·   Fotogramas: —",
            left,
            info_y + 8.0,
            10.5,
            rgb(156, 163, 181),
        );
    }

    if app.warnings_open {
        if let Some(document) = app.document.as_ref() {
            let warning_rect = Rect::new(
                panel.x + panel.w + 8.0,
                panel.y + panel.h - 180.0,
                360.0,
                170.0,
            );
            draw_rectangle(
                warning_rect.x,
                warning_rect.y,
                warning_rect.w,
                warning_rect.h,
                rgb(22, 23, 31),
            );
            draw_rectangle_lines(
                warning_rect.x,
                warning_rect.y,
                warning_rect.w,
                warning_rect.h,
                1.0,
                rgb(91, 76, 57),
            );
            for (index, warning) in document.warnings.iter().take(7).enumerate() {
                draw_text(
                    &truncate_text(warning, 56),
                    warning_rect.x + 9.0,
                    warning_rect.y + 18.0 + index as f32 * 21.0,
                    10.0,
                    rgb(221, 190, 144),
                );
            }
        }
    }
}

fn draw_preview(app: &mut AppState, panel: Rect) {
    draw_panel(panel);
    let left = panel.x + 15.0;
    draw_text(
        "VISTA PREVIA",
        left,
        panel.y + 25.0,
        12.0,
        rgb(230, 232, 241),
    );
    if let Some(document) = app.document.as_ref() {
        draw_text(
            &truncate_text(&document.folder.display().to_string(), 74),
            left + 112.0,
            panel.y + 25.0,
            10.0,
            rgb(132, 139, 157),
        );
    }
    let viewport = Rect::new(
        panel.x + 10.0,
        panel.y + 38.0,
        panel.w - 20.0,
        panel.h - 48.0,
    );

    if let Some(document) = app.document.as_ref() {
        let commands = document.collect_commands(&app.current_symbol, app.current_frame);
        app.last_command_count = commands.len();
        draw_flx_frame(document, &commands, viewport, app.zoom);
    } else {
        draw_checkerboard(viewport);
        draw_centered_text(
            "Abre una carpeta con Animation.json y spritemap.",
            viewport,
            15.0,
            rgb(210, 212, 222),
        );
    }

    let mouse = mouse_position();
    let (_wheel_x, wheel_y) = mouse_wheel();
    if viewport.contains(vec2(mouse.0, mouse.1)) && wheel_y.abs() > 0.0 {
        app.zoom = (app.zoom * if wheel_y > 0.0 { 1.1 } else { 1.0 / 1.1 }).clamp(0.2, 4.0);
        app.zoom_label = format!("{:.0}%", app.zoom * 100.0);
    }
}

fn draw_timeline(app: &mut AppState, y: f32, screen_w: f32) {
    let rect = Rect::new(22.0, y, screen_w - 44.0, 58.0);
    draw_panel(rect);

    let (frame_count, labels) = if let Some(document) = app.document.as_ref() {
        (
            document.frame_count(&app.current_symbol),
            document.labels_at(&app.current_symbol, app.current_frame),
        )
    } else {
        (0, Vec::new())
    };
    let label = if labels.is_empty() {
        "sin etiqueta".to_string()
    } else {
        labels.join(" · ")
    };
    let left_text = if frame_count == 0 {
        "Fotograma —/—".to_string()
    } else {
        format!(
            "Fotograma {}/{} · {}",
            app.current_frame + 1,
            frame_count,
            label
        )
    };
    draw_text(
        &truncate_text(&left_text, 72),
        rect.x + 12.0,
        rect.y + 22.0,
        11.0,
        rgb(221, 223, 233),
    );

    let bar = Rect::new(rect.x + 14.0, rect.y + 35.0, rect.w - 28.0, 10.0);
    draw_rectangle(bar.x, bar.y + 3.0, bar.w, 4.0, rgb(57, 60, 74));
    let ratio = if frame_count <= 1 {
        0.0
    } else {
        app.current_frame as f32 / (frame_count - 1) as f32
    };
    draw_rectangle(bar.x, bar.y + 3.0, bar.w * ratio, 4.0, rgb(181, 160, 255));
    let knob_x = bar.x + bar.w * ratio;
    draw_circle(knob_x, bar.y + 5.0, 6.0, rgb(225, 216, 255));

    let mouse = mouse_position();
    if frame_count > 0
        && bar.contains(vec2(mouse.0, mouse.1))
        && (is_mouse_button_pressed(MouseButton::Left) || is_mouse_button_down(MouseButton::Left))
    {
        let amount = ((mouse.0 - bar.x) / bar.w).clamp(0.0, 1.0);
        app.pause();
        app.seek((amount * (frame_count - 1) as f32).round() as usize);
    }
}

fn draw_status(app: &AppState, screen_w: f32, screen_h: f32) {
    let color = if app.status_ok {
        rgb(131, 223, 177)
    } else {
        rgb(255, 145, 145)
    };
    draw_text(
        &truncate_text(&app.status, 140),
        24.0,
        screen_h - 10.0,
        10.0,
        color,
    );
    if app.document.is_some() {
        draw_text(
            &format!("{} elementos", app.last_command_count),
            screen_w - 116.0,
            screen_h - 10.0,
            10.0,
            rgb(133, 140, 159),
        );
    }
}

fn export_current_frame(app: &mut AppState) {
    let Some(document) = app.document.as_ref() else {
        return;
    };
    let commands = document.collect_commands(&app.current_symbol, app.current_frame);
    let symbol = app.current_symbol.replace([' ', '/', '\\'], "_");
    let frame = app.current_frame + 1;
    let image = render_to_image(document, &commands, 1280, 720, app.zoom);

    #[cfg(not(target_os = "android"))]
    {
        let dialog = FileDialog::new()
            .set_title("Guardar fotograma FlxAnimate")
            .add_filter("Imagen PNG", &["png"])
            .set_file_name(&format!("{symbol}_{frame:04}.png"));
        if let Some(path) = dialog.save_file() {
            match image.save(&path) {
                Ok(()) => app.set_status(format!("PNG guardado: {}", path.display()), true),
                Err(error) => app.set_status(format!("No se pudo guardar el PNG: {error}"), false),
            }
        }
    }

    #[cfg(target_os = "android")]
    app.set_status("Exportar PNG no está disponible en Android.", false);
}

fn draw_panel(rect: Rect) {
    draw_rectangle(rect.x, rect.y, rect.w, rect.h, rgb(21, 23, 32));
    draw_rectangle_lines(rect.x, rect.y, rect.w, rect.h, 1.0, rgb(48, 52, 67));
}

fn section_title(label: &str, x: f32, y: f32) {
    draw_text(label, x, y, 11.0, rgb(181, 160, 255));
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
    draw_centered_text(label, rect, 12.0, text_color);
    clicked
}

fn draw_centered_text(label: &str, rect: Rect, size: f32, color: Color) {
    let measured = measure_text(label, None, size as u16, 1.0);
    draw_text(
        label,
        rect.x + (rect.w - measured.width) * 0.5,
        rect.y + rect.h * 0.5 + measured.height * 0.35,
        size,
        color,
    );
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

fn window_conf() -> Conf {
    Conf {
        window_title: APP_TITLE.to_string(),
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
    let default_folder = PathBuf::from(DEFAULT_FOLDER);
    if default_folder.is_dir() {
        app.load_folder(default_folder);
    }

    loop {
        let delta = get_frame_time();
        app.update_playback(delta);

        if is_key_pressed(KeyCode::Space) {
            app.toggle_play();
        }
        if is_key_pressed(KeyCode::Left) {
            app.pause();
            app.seek(app.current_frame.saturating_sub(1));
        }
        if is_key_pressed(KeyCode::Right) {
            app.pause();
            app.seek(app.current_frame.saturating_add(1));
        }
        if is_key_pressed(KeyCode::Home) {
            app.pause();
            app.seek(0);
        }
        if is_key_pressed(KeyCode::End) {
            app.pause();
            app.seek(app.frame_max());
        }
        if is_key_pressed(KeyCode::Escape) {
            app.symbol_dropdown = false;
            app.warnings_open = false;
        }

        clear_background(rgb(12, 13, 18));
        update_and_draw(&mut app);
        next_frame().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affine_composition_matches_parent_then_child_order() {
        let parent = Affine {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: 2.0,
            tx: 10.0,
            ty: 20.0,
        };
        let child = Affine {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 3.0,
            ty: 4.0,
        };
        let result = parent.then(child);
        assert_eq!((result.tx, result.ty), (16.0, 28.0));
        assert_eq!((result.a, result.d), (2.0, 2.0));
    }

    #[test]
    fn matrix_reads_compact_mx_and_adds_bitmap_position() {
        let instance: Value = serde_json::json!({
            "MX": [1.0, 0.0, 0.0, 1.0, 5.0, 7.0],
            "bitmap": {"POS": {"x": 10.0, "y": 20.0}}
        });
        let matrix = matrix_from_instance(&instance);
        assert_eq!((matrix.tx, matrix.ty), (15.0, 27.0));
    }

    #[test]
    fn matrix_reads_the_two_dimensional_components_from_m3d() {
        let instance: Value = serde_json::json!({
            "M3D": [2.0, 3.0, 0.0, 0.0, 4.0, 5.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 6.0, 7.0, 0.0, 1.0]
        });
        let matrix = matrix_from_instance(&instance);
        assert_eq!(
            (matrix.a, matrix.b, matrix.c, matrix.d, matrix.tx, matrix.ty),
            (2.0, 3.0, 4.0, 5.0, 6.0, 7.0)
        );
    }

    #[test]
    fn keyframe_duration_and_loop_modes_are_respected() {
        let source: Value = serde_json::json!({
            "L": [{
                "LN": "base",
                "FR": [{"I": 4, "DU": 3, "N": "hit", "E": []}]
            }]
        });
        let timeline = parse_timeline(&source).unwrap();
        assert_eq!(timeline.frame_count, 7);
        assert_eq!(keyframe_at(&timeline.layers[0], 5).unwrap().label, "hit");
        assert!(keyframe_at(&timeline.layers[0], 7).is_none());

        let instance: Value = serde_json::json!({"FF": 2, "LP": "PO"});
        assert_eq!(instance_frame(&instance, 20, 6), 5);
        let reverse: Value = serde_json::json!({"FF": 1, "LP": "LPR"});
        assert_eq!(instance_frame(&reverse, 0, 6), 4);
    }
}
