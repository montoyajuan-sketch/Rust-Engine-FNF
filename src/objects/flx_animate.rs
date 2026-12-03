//! Runtime reader for Adobe Animate (FlxAnimate) texture-atlas exports.
//!
//! Animation.json contains a root timeline plus reusable nested symbols.
//! Each symbol timeline is resolved recursively and its 2D transforms are
//! accumulated before drawing the referenced spritemap crop.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use image::ImageFormat;
use macroquad::models::{Mesh, Vertex, draw_mesh};
use macroquad::prelude::{Color, FilterMode, Texture2D, vec2};
use serde_json::Value;

use crate::backend::mod_support;

#[derive(Clone, Copy, Debug)]
struct Affine2 {
    // x' = a*x + c*y + tx; y' = b*x + d*y + ty
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    tx: f32,
    ty: f32,
}

impl Affine2 {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    fn from_matrix(value: &Value) -> Self {
        if value.is_object() {
            return Self {
                a: number(value, "m00", 1.0),
                b: number(value, "m01", 0.0),
                c: number(value, "m10", 0.0),
                d: number(value, "m11", 1.0),
                tx: number(value, "m30", 0.0),
                ty: number(value, "m31", 0.0),
            };
        }
        let Some(values) = value.as_array() else {
            return Self::IDENTITY;
        };

        // Adobe Animate M3D is a column-major 4x4 matrix. Some exporters also
        // emit a compact six-value 2D matrix [a,b,c,d,tx,ty].
        if values.len() >= 16 {
            return Self {
                a: number_at(values, 0, 1.0),
                b: number_at(values, 1, 0.0),
                c: number_at(values, 4, 0.0),
                d: number_at(values, 5, 1.0),
                tx: number_at(values, 12, 0.0),
                ty: number_at(values, 13, 0.0),
            };
        }
        if values.len() >= 6 {
            return Self {
                a: number_at(values, 0, 1.0),
                b: number_at(values, 1, 0.0),
                c: number_at(values, 2, 0.0),
                d: number_at(values, 3, 1.0),
                tx: number_at(values, 4, 0.0),
                ty: number_at(values, 5, 0.0),
            };
        }
        Self::IDENTITY
    }

    fn with_pivot(mut self, pivot: [f32; 2]) -> Self {
        self.tx -= self.a * pivot[0] + self.c * pivot[1];
        self.ty -= self.b * pivot[0] + self.d * pivot[1];
        self
    }

    fn from_instance(instance: &Value) -> Self {
        let matrix = instance.get("M3D").or_else(|| instance.get("MX"));
        let mut result = matrix.map(Self::from_matrix).unwrap_or(Self::IDENTITY);
        let position = instance
            .get("bitmap")
            .and_then(|bitmap| bitmap.get("POS"))
            .or_else(|| instance.get("POS"));
        if let Some(position) = position {
            result.tx += number(position, "x", 0.0);
            result.ty += number(position, "y", 0.0);
        }
        result
    }

    fn then(self, child: Self) -> Self {
        // Parent * child: nested symbol transforms are local to their parent.
        Self {
            a: self.a * child.a + self.c * child.b,
            b: self.b * child.a + self.d * child.b,
            c: self.a * child.c + self.c * child.d,
            d: self.b * child.c + self.d * child.d,
            tx: self.a * child.tx + self.c * child.ty + self.tx,
            ty: self.b * child.tx + self.d * child.ty + self.ty,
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
}

#[derive(Clone, Debug)]
struct AtlasSprite {
    source: macroquad::prelude::Rect,
    rotated: bool,
    atlas_index: usize,
}

#[derive(Clone, Debug)]
struct Timeline {
    layers: Vec<TimelineLayer>,
    frame_count: usize,
    labels: HashMap<String, usize>,
}

#[derive(Clone, Debug)]
struct TimelineLayer {
    visible: bool,
    keyframes: Vec<Keyframe>,
}

#[derive(Clone, Debug)]
struct Keyframe {
    start: usize,
    duration: usize,
    alpha: f32,
    elements: Vec<TimelineElement>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SymbolKind {
    Graphic,
    MovieClip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoopMode {
    Loop,
    PlayOnce,
    SingleFrame,
}

impl LoopMode {
    fn from_export(value: Option<&str>) -> Self {
        match value
            .unwrap_or("LP")
            .trim_end_matches('R')
            .to_ascii_uppercase()
            .as_str()
        {
            "PO" | "PLAYONCE" | "PLAY_ONCE" => Self::PlayOnce,
            "SF" | "SINGLEFRAME" | "SINGLE_FRAME" => Self::SingleFrame,
            // FlxAnimate symbols loop unless explicitly marked otherwise.
            _ => Self::Loop,
        }
    }
}

#[derive(Clone, Debug)]
enum TimelineElement {
    Symbol {
        name: String,
        instance_name: String,
        /// Disambiguates two instances of the same symbol on one layer.
        occurrence: usize,
        frame: usize,
        kind: SymbolKind,
        loop_mode: LoopMode,
        transform: Affine2,
        pivot: [f32; 2],
        alpha: f32,
        visible: bool,
        reverse: bool,
    },
    AtlasSprite {
        name: String,
        transform: Affine2,
        alpha: f32,
        visible: bool,
    },
}

#[derive(Clone, Debug)]
struct ParsedFlxAnimate {
    root: Timeline,
    /// Symbol name of the root `AN` timeline. Adobe Animate exports expose the
    /// root as a symbol too, so `addBySymbol` can target it even when it is not
    /// duplicated inside `SD.S`.
    root_symbol: String,
    symbols: HashMap<String, Timeline>,
    sprites: HashMap<String, AtlasSprite>,
    stage_instance: Option<Value>,
    framerate: f32,
}

#[derive(Clone, Debug)]
pub struct FlxAnimateAtlas {
    textures: Vec<Texture2D>,
    data: ParsedFlxAnimate,
}

impl FlxAnimateAtlas {
    /// Load an Adobe Animate export folder, e.g. characters/picoBlazin.
    pub async fn load(image_folder: &str, antialiasing: bool) -> Option<Self> {
        Self::load_from_mod(image_folder, antialiasing, None).await
    }

    /// Load all FlxAnimate files from the source mod of an equipped character.
    pub async fn load_from_mod(
        image_folder: &str,
        antialiasing: bool,
        mod_folder: Option<&str>,
    ) -> Option<Self> {
        Self::load_from_mod_sync(image_folder, antialiasing, mod_folder)
    }

    /// Synchronous variant used by Lua's `loadAnimateAtlas`, which runs inside
    /// a gameplay callback and cannot await the render loop.
    pub fn load_from_mod_sync(
        image_folder: &str,
        antialiasing: bool,
        mod_folder: Option<&str>,
    ) -> Option<Self> {
        let requested_folder = Path::new("assets/images").join(image_folder);
        let animation_path = mod_support::resolve_asset_path_from_mod(
            requested_folder.join("Animation.json"),
            mod_folder,
        );
        let folder = animation_path.parent()?.to_path_buf();

        let mut animation = read_json_file(&animation_path).ok()?;
        load_library_symbols(&folder, &mut animation);

        // Psych's Animate exports may contain spritemap.json, spritemap1.json,
        // spritemap2.json, etc. Each map owns its PNG and sprite indices.
        let map_paths = find_spritemaps(&folder).ok()?;
        let mut spritemaps = Vec::new();
        let mut textures = Vec::new();
        for map_path in map_paths {
            let Ok(spritemap) = read_json_file(&map_path) else {
                continue;
            };
            let metadata = spritemap.get("meta").or_else(|| spritemap.get("META"));
            let image_name = metadata
                .and_then(|value| value.get("image"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let mut image_candidates = Vec::new();
            if !image_name.is_empty() {
                image_candidates.push(folder.join(image_name));
            }
            image_candidates.push(map_path.with_extension("png"));
            let Some(image_path) = image_candidates.into_iter().find(|path| path.is_file()) else {
                continue;
            };

            let encoded = fs::read(&image_path).ok()?;
            let decoded = image::load_from_memory_with_format(&encoded, ImageFormat::Png).ok()?;
            let atlas = decoded.to_rgba8();
            let (width, height) = atlas.dimensions();
            if width == 0
                || height == 0
                || width > u16::MAX as u32
                || height > u16::MAX as u32
                || width as u64 * height as u64 > 64_000_000
            {
                continue;
            }

            let texture = Texture2D::from_rgba8(width as u16, height as u16, atlas.as_raw());
            texture.set_filter(if antialiasing {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
            spritemaps.push(spritemap);
            textures.push(texture);
        }

        let data = parse_export_many(&animation, &spritemaps)?;
        if textures.is_empty() || data.sprites.is_empty() {
            return None;
        }

        Some(Self { textures, data })
    }

    pub fn framerate(&self) -> f32 {
        self.data.framerate
    }

    pub fn frame_count(&self) -> usize {
        self.data.root.frame_count
    }

    /// Resolve a named root-timeline frame label (case-insensitive).
    pub fn frame_for_label(&self, label: &str) -> Option<usize> {
        self.data
            .root
            .labels
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(label))
            .map(|(_, frame)| *frame)
    }

    /// Render one root-timeline frame at the character's world position.
    pub fn draw_frame(
        &self,
        frame: usize,
        position: macroquad::math::Vec2,
        scale: f32,
        alpha: f32,
        flip_x: bool,
    ) {
        self.draw_frame_tinted(
            frame,
            position,
            scale,
            Color::new(1.0, 1.0, 1.0, alpha.clamp(0.0, 1.0)),
            flip_x,
        );
    }

    /// Render an Animate frame with the same RGB tint used by FlxSprite.color.
    pub fn draw_frame_tinted(
        &self,
        frame: usize,
        position: macroquad::math::Vec2,
        scale: f32,
        tint: Color,
        flip_x: bool,
    ) {
        if self.data.root.frame_count == 0 || tint.a <= 0.0 {
            return;
        }

        let scale = scale.max(0.001);
        let world = Affine2 {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: scale,
            tx: position.x,
            ty: position.y,
        };

        // StageInstance is the outer Animate symbol. Its matrix and alpha are
        // part of the character's real transform, not optional editor metadata.
        let (root, root_frame, root_tint) = if let Some(stage) = self.data.stage_instance.as_ref() {
            let local = Affine2::from_instance(stage);
            (
                world.then(local),
                instance_frame(stage, frame, self.data.root.frame_count),
                with_alpha(tint, alpha_from_color(stage.get("C"))),
            )
        } else {
            (
                world,
                frame.min(self.data.root.frame_count.saturating_sub(1)),
                tint,
            )
        };

        if root_tint.a <= 0.0 {
            return;
        }
        let mut stack = HashSet::new();
        self.draw_timeline(
            &self.data.root,
            root_frame,
            root,
            root_tint,
            flip_x,
            &mut stack,
            0,
        );
    }

    /// Number of frames in a library symbol. Psych's `addBySymbol` uses the
    /// whole symbol timeline, while `addBySymbolIndices` selects specific ones.
    pub fn symbol_frame_count(&self, symbol: &str) -> Option<usize> {
        self.symbol_timeline(symbol)
            .map(|timeline| timeline.frame_count)
    }

    fn symbol_timeline(&self, symbol: &str) -> Option<&Timeline> {
        let symbol = symbol.trim();
        if let Some(timeline) = self
            .data
            .symbols
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(symbol))
            .map(|(_, timeline)| timeline)
        {
            return Some(timeline);
        }
        // Adobe Animate stores the root animation in `AN`, not in `SD.S`.
        // Psych's symbol dictionary still makes that root symbol available to
        // `addBySymbol`, which real mods use for cutscene timelines.
        (!self.data.root_symbol.is_empty() && self.data.root_symbol.eq_ignore_ascii_case(symbol))
            .then_some(&self.data.root)
    }

    /// Draws a full library symbol timeline at an arbitrary transform. Lua
    /// FlxAnimate sprites use this instead of the root character timeline.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_symbol_frame(
        &self,
        symbol: &str,
        frame: usize,
        position: macroquad::math::Vec2,
        scale_x: f32,
        scale_y: f32,
        rotation: f32,
        tint: Color,
        flip_x: bool,
    ) {
        let Some(timeline) = self.symbol_timeline(symbol) else {
            return;
        };
        if timeline.frame_count == 0 || tint.a <= 0.0 {
            return;
        }

        let (sin, cos) = rotation.to_radians().sin_cos();
        let scale_x = scale_x.max(0.001);
        let scale_y = scale_y.max(0.001);
        let world = Affine2 {
            a: cos * scale_x,
            b: sin * scale_x,
            c: -sin * scale_y,
            d: cos * scale_y,
            tx: position.x,
            ty: position.y,
        };
        let mut stack = HashSet::new();
        self.draw_timeline(
            timeline,
            frame.min(timeline.frame_count.saturating_sub(1)),
            world,
            tint,
            flip_x,
            &mut stack,
            0,
        );
    }

    fn draw_symbol(
        &self,
        name: &str,
        frame: usize,
        transform: Affine2,
        tint: Color,
        flip_x: bool,
        stack: &mut HashSet<String>,
        depth: usize,
    ) {
        if depth >= 32 || !stack.insert(name.to_string()) {
            return;
        }
        if let Some(timeline) = self.symbol_timeline(name) {
            let frame = frame.min(timeline.frame_count.saturating_sub(1));
            self.draw_timeline(timeline, frame, transform, tint, flip_x, stack, depth);
        }
        stack.remove(name);
    }

    fn draw_timeline(
        &self,
        timeline: &Timeline,
        frame: usize,
        parent: Affine2,
        tint: Color,
        flip_x: bool,
        stack: &mut HashSet<String>,
        depth: usize,
    ) {
        if depth >= 32 {
            return;
        }

        // Back-to-front drawing preserves the layer stack from Animate.
        for layer in timeline.layers.iter().rev() {
            if !layer.visible {
                continue;
            }
            let Some(keyframe) =
                layer.keyframes.iter().rev().find(|key| {
                    frame >= key.start && frame < key.start.saturating_add(key.duration)
                })
            else {
                continue;
            };

            let frame_tint = with_alpha(tint, keyframe.alpha);
            if frame_tint.a <= 0.0 {
                continue;
            }

            for element in &keyframe.elements {
                match element {
                    TimelineElement::Symbol {
                        name,
                        instance_name,
                        occurrence,
                        frame: first_frame,
                        kind,
                        loop_mode,
                        transform,
                        pivot,
                        alpha,
                        visible,
                        reverse,
                    } => {
                        if !visible {
                            continue;
                        }
                        let local = transform.with_pivot(*pivot);
                        let composed = parent.then(local);
                        let timeline_len = self
                            .data
                            .symbols
                            .get(name)
                            .map_or(1, |symbol| symbol.frame_count.max(1));

                        let mut resolved_frame = match kind {
                            SymbolKind::Graphic => graphic_local_frame(
                                frame,
                                keyframe.start,
                                *first_frame,
                                timeline_len,
                                *loop_mode,
                            ),
                            SymbolKind::MovieClip => {
                                let instance_start = movie_clip_instance_start(
                                    layer,
                                    keyframe.start,
                                    name,
                                    instance_name,
                                    *occurrence,
                                );
                                movie_clip_local_frame(
                                    frame,
                                    instance_start,
                                    timeline_len,
                                    *loop_mode,
                                    *first_frame,
                                )
                            }
                        };
                        if *reverse && timeline_len > 0 {
                            resolved_frame = timeline_len - 1 - (resolved_frame % timeline_len);
                        }

                        self.draw_symbol(
                            name,
                            resolved_frame,
                            composed,
                            with_alpha(frame_tint, *alpha),
                            flip_x,
                            stack,
                            depth + 1,
                        );
                    }
                    TimelineElement::AtlasSprite {
                        name,
                        transform,
                        alpha,
                        visible,
                    } => {
                        if !visible {
                            continue;
                        }
                        let Some(sprite) = self.data.sprites.get(name) else {
                            continue;
                        };
                        let composed = parent.then(*transform);
                        self.draw_atlas_sprite(
                            sprite,
                            composed,
                            with_alpha(frame_tint, *alpha),
                            flip_x,
                        );
                    }
                }
            }
        }
    }

    fn draw_atlas_sprite(
        &self,
        sprite: &AtlasSprite,
        transform: Affine2,
        tint: Color,
        flip_x: bool,
    ) {
        if tint.a <= 0.0 {
            return;
        }
        let Some(texture) = self.textures.get(sprite.atlas_index) else {
            return;
        };

        // Animate's atlas packer rotates some crops. Build the destination quad
        // from the full affine matrix and rotate only the UV mapping, preserving
        // shear, non-uniform scale, mirroring and nested transforms.
        let width = if sprite.rotated {
            sprite.source.h
        } else {
            sprite.source.w
        };
        let height = if sprite.rotated {
            sprite.source.w
        } else {
            sprite.source.h
        };
        let points = transform.corners(width, height);
        let texture_width = texture.width().max(1.0);
        let texture_height = texture.height().max(1.0);
        let left = sprite.source.x / texture_width;
        let top = sprite.source.y / texture_height;
        let right = (sprite.source.x + sprite.source.w) / texture_width;
        let bottom = (sprite.source.y + sprite.source.h) / texture_height;

        let mut uvs = if sprite.rotated {
            [
                vec2(right, top),
                vec2(right, bottom),
                vec2(left, bottom),
                vec2(left, top),
            ]
        } else {
            [
                vec2(left, top),
                vec2(right, top),
                vec2(right, bottom),
                vec2(left, bottom),
            ]
        };
        if flip_x {
            for uv in &mut uvs {
                uv.x = left + right - uv.x;
            }
        }

        let vertices = (0..4)
            .map(|index| {
                Vertex::new(
                    points[index][0],
                    points[index][1],
                    0.0,
                    uvs[index].x,
                    uvs[index].y,
                    tint,
                )
            })
            .collect();
        let mesh = Mesh {
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
            texture: Some(texture.clone()),
        };
        draw_mesh(&mesh);
    }
}

fn with_alpha(mut color: Color, alpha: f32) -> Color {
    color.a = (color.a * alpha).clamp(0.0, 1.0);
    color
}

fn alpha_from_color(color_data: Option<&Value>) -> f32 {
    let Some(color) = color_data.filter(|value| value.is_object()) else {
        return 1.0;
    };
    let mode = color
        .get("M")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase();
    let alpha = color.get("AM").or_else(|| {
        if matches!(mode.as_str(), "ALPHA" | "A") {
            color.get("A")
        } else {
            None
        }
    });
    alpha.map_or(1.0, |value| number_value(value, 1.0).clamp(0.0, 1.0))
}

fn number_value(value: &Value, fallback: f32) -> f32 {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<f64>().ok()))
        .map(|number| number as f32)
        .filter(|number| number.is_finite())
        .unwrap_or(fallback)
}

fn bitmap_name(value: &Value) -> Option<String> {
    value
        .get("N")
        .or_else(|| value.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| value.as_str().map(str::to_string))
        .or_else(|| value.as_u64().map(|index| format!("{index:04}")))
}

fn instance_frame(instance: &Value, local_frame: usize, symbol_length: usize) -> usize {
    let len = symbol_length.max(1);
    let first = instance["FF"].as_u64().unwrap_or(0) as usize;
    let loop_code = instance["LP"].as_str().unwrap_or("LP").to_ascii_uppercase();
    let reverse = loop_code.ends_with('R');
    let mode = LoopMode::from_export(Some(&loop_code));
    let mut index = match mode {
        LoopMode::SingleFrame => first.min(len - 1),
        LoopMode::PlayOnce => first.saturating_add(local_frame).min(len - 1),
        LoopMode::Loop => first.saturating_add(local_frame) % len,
    };
    if reverse {
        index = len - 1 - (index % len);
    }
    index
}

fn read_json_file(path: &Path) -> Result<Value, String> {
    let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
    if metadata.len() > 128 * 1024 * 1024 {
        return Err(format!("{} excede 128 MB.", path.display()));
    }
    let raw = fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("JSON inválido en {}: {error}", path.display()))
}

fn find_spritemaps(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = fs::read_dir(folder)
        .map_err(|error| error.to_string())?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem.to_ascii_lowercase().starts_with("spritemap"))
        })
        .collect::<Vec<_>>();

    paths.sort_by_key(|path| {
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        let suffix = stem.get("spritemap".len()..).unwrap_or("");
        if suffix.is_empty() {
            (0usize, 0usize, stem.to_ascii_lowercase())
        } else {
            (
                1usize,
                suffix.parse::<usize>().unwrap_or(usize::MAX),
                stem.to_ascii_lowercase(),
            )
        }
    });
    if paths.is_empty() {
        return Err("No encontré spritemap*.json en el atlas.".to_string());
    }
    Ok(paths)
}

fn collect_library_json(folder: &Path, output: &mut Vec<PathBuf>, depth: usize) {
    if depth > 24 || output.len() >= 20_000 {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_library_json(&path, output, depth + 1);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        {
            output.push(path);
        }
    }
}

fn load_library_symbols(folder: &Path, animation: &mut Value) {
    let library_dir = folder.join("LIBRARY");
    if !library_dir.is_dir() {
        return;
    }
    let Some(symbols) = animation
        .get_mut("SD")
        .and_then(|sd| sd.get_mut("S"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };

    let mut files = Vec::new();
    collect_library_json(&library_dir, &mut files, 0);
    files.sort_by_key(|path| {
        path.strip_prefix(&library_dir)
            .unwrap_or(path)
            .to_string_lossy()
            .to_ascii_lowercase()
    });

    let mut known = symbols
        .iter()
        .filter_map(|symbol| symbol["SN"].as_str().map(str::to_string))
        .collect::<HashSet<_>>();
    for path in files {
        let Ok(data) = read_json_file(&path) else {
            continue;
        };
        let timeline = data
            .get("TL")
            .or_else(|| data.get("TIMELINE"))
            .unwrap_or(&data);
        if timeline
            .get("L")
            .or_else(|| timeline.get("LAYERS"))
            .is_none()
        {
            continue;
        }
        let name = path
            .strip_prefix(&library_dir)
            .unwrap_or(&path)
            .with_extension("")
            .to_string_lossy()
            .replace('\\', "/");
        if !known.insert(name.clone()) {
            continue;
        }
        symbols.push(serde_json::json!({
            "SN": name,
            "TL": timeline.clone()
        }));
    }
}

fn parse_export(animation: &Value, spritemap: &Value) -> Option<ParsedFlxAnimate> {
    parse_export_many(animation, std::slice::from_ref(spritemap))
}

fn parse_export_many(animation: &Value, spritemaps: &[Value]) -> Option<ParsedFlxAnimate> {
    let root = parse_timeline(&animation["AN"]["TL"])?;
    if root.frame_count == 0 {
        return None;
    }

    let mut symbols = HashMap::new();
    for symbol in animation["SD"]["S"].as_array()? {
        let Some(name) = symbol["SN"].as_str() else {
            continue;
        };
        if let Some(timeline) = parse_timeline(&symbol["TL"]) {
            symbols.insert(name.to_string(), timeline);
        }
    }

    let mut sprites = HashMap::new();
    for (atlas_index, spritemap) in spritemaps.iter().enumerate() {
        let Some(entries) = spritemap["ATLAS"]["SPRITES"].as_array() else {
            continue;
        };
        for entry in entries {
            let sprite = entry.get("SPRITE").unwrap_or(entry);
            let Some(name) = sprite["name"].as_str() else {
                continue;
            };
            let (Some(x), Some(y), Some(w), Some(h)) = (
                sprite["x"].as_f64(),
                sprite["y"].as_f64(),
                sprite["w"].as_f64(),
                sprite["h"].as_f64(),
            ) else {
                continue;
            };
            if x < 0.0 || y < 0.0 || w <= 0.0 || h <= 0.0 {
                continue;
            }
            sprites.insert(
                name.to_string(),
                AtlasSprite {
                    source: macroquad::prelude::Rect::new(x as f32, y as f32, w as f32, h as f32),
                    rotated: sprite["rotated"].as_bool().unwrap_or(false),
                    atlas_index,
                },
            );
        }
    }

    if sprites.is_empty() || symbols.is_empty() {
        return None;
    }

    let framerate = animation["MD"]["FRT"]
        .as_f64()
        .map(|value| value as f32)
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(24.0);

    let stage_instance = animation["AN"]["STI"]["SI"]
        .as_object()
        .map(|_| animation["AN"]["STI"]["SI"].clone());

    Some(ParsedFlxAnimate {
        root,
        root_symbol: animation["AN"]["SN"].as_str().unwrap_or("").to_string(),
        symbols,
        sprites,
        stage_instance,
        framerate,
    })
}

fn parse_timeline(value: &Value) -> Option<Timeline> {
    let layer_values = value.get("L").or_else(|| value.get("LAYERS"))?.as_array()?;
    let mut layers = Vec::new();
    let mut frame_count = 1usize;
    let mut labels = HashMap::new();

    for layer in layer_values {
        let visible = layer
            .get("visible")
            .or_else(|| layer.get("V"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let Some(frame_values) = layer.get("FR").or_else(|| layer.get("Frames")) else {
            layers.push(TimelineLayer {
                visible,
                keyframes: Vec::new(),
            });
            continue;
        };
        let mut keyframes = Vec::new();

        for frame in frame_values.as_array().into_iter().flatten() {
            let start = frame
                .get("I")
                .or_else(|| frame.get("index"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let duration = frame
                .get("DU")
                .or_else(|| frame.get("duration"))
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .max(1) as usize;
            frame_count = frame_count.max(start.saturating_add(duration));
            if let Some(label) = frame
                .get("N")
                .or_else(|| frame.get("name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|label| !label.is_empty())
            {
                labels.entry(label.to_string()).or_insert(start);
            }
            let frame_alpha = alpha_from_color(frame.get("C").or_else(|| frame.get("color")));
            let mut elements = Vec::new();

            let mut symbol_occurrences: HashMap<(String, String), usize> = HashMap::new();
            let element_values = frame.get("E").or_else(|| frame.get("elements"));
            for element in element_values
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(symbol) = element.get("SI").filter(|value| value.is_object()) {
                    if let Some(bitmap) = symbol.get("bitmap") {
                        if let Some(name) = bitmap_name(bitmap) {
                            elements.push(TimelineElement::AtlasSprite {
                                name,
                                transform: Affine2::from_instance(symbol),
                                alpha: alpha_from_color(symbol.get("C")),
                                visible: symbol
                                    .get("V")
                                    .or_else(|| symbol.get("visible"))
                                    .and_then(Value::as_bool)
                                    .unwrap_or(true),
                            });
                            continue;
                        }
                    }

                    let Some(name) = symbol.get("SN").and_then(Value::as_str) else {
                        continue;
                    };
                    let instance_name = symbol
                        .get("IN")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let occurrence_key = (name.to_string(), instance_name.clone());
                    let occurrence = symbol_occurrences.entry(occurrence_key).or_default();
                    let occurrence_index = *occurrence;
                    *occurrence += 1;

                    let loop_code = symbol
                        .get("LP")
                        .and_then(Value::as_str)
                        .unwrap_or("LP")
                        .to_ascii_uppercase();
                    let reverse = loop_code.ends_with('R');
                    let pivot = [
                        number(&symbol["TRP"], "x", 0.0),
                        number(&symbol["TRP"], "y", 0.0),
                    ];
                    elements.push(TimelineElement::Symbol {
                        name: name.to_string(),
                        instance_name,
                        occurrence: occurrence_index,
                        frame: symbol["FF"].as_u64().unwrap_or(0) as usize,
                        kind: if symbol["ST"].as_str().is_some_and(|kind| {
                            kind.eq_ignore_ascii_case("MC")
                                || kind.eq_ignore_ascii_case("MOVIECLIP")
                        }) {
                            SymbolKind::MovieClip
                        } else {
                            SymbolKind::Graphic
                        },
                        loop_mode: LoopMode::from_export(Some(&loop_code)),
                        transform: Affine2::from_instance(symbol),
                        pivot,
                        alpha: alpha_from_color(symbol.get("C")),
                        visible: symbol
                            .get("V")
                            .or_else(|| symbol.get("visible"))
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                        reverse,
                    });
                } else if let Some(atlas_sprite) = element.get("ASI") {
                    let Some(name) = bitmap_name(atlas_sprite) else {
                        continue;
                    };
                    elements.push(TimelineElement::AtlasSprite {
                        name,
                        transform: Affine2::from_instance(atlas_sprite),
                        alpha: alpha_from_color(atlas_sprite.get("C")),
                        visible: atlas_sprite
                            .get("V")
                            .or_else(|| atlas_sprite.get("visible"))
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                    });
                }
            }
            keyframes.push(Keyframe {
                start,
                duration,
                alpha: frame_alpha,
                elements,
            });
        }
        keyframes.sort_by_key(|frame| frame.start);
        layers.push(TimelineLayer { visible, keyframes });
    }

    Some(Timeline {
        layers,
        frame_count,
        labels,
    })
}

/// Adapted from AniCraft's timeline evaluator (MIT OR Apache-2.0):
/// https://github.com/storytold/anicraft/blob/main/crates/doc/src/eval.rs
/// Graphic symbols follow the parent keyframe's local time.
fn graphic_local_frame(
    parent_frame: usize,
    keyframe_start: usize,
    first_frame: usize,
    timeline_len: usize,
    loop_mode: LoopMode,
) -> usize {
    let len = timeline_len.max(1);
    let offset = parent_frame.saturating_sub(keyframe_start);
    match loop_mode {
        LoopMode::Loop => first_frame.saturating_add(offset) % len,
        LoopMode::PlayOnce => first_frame.saturating_add(offset).min(len - 1),
        LoopMode::SingleFrame => first_frame.min(len - 1),
    }
}

/// MovieClips run on their own playhead, independent of the Graphic keyframe's FF.
fn movie_clip_local_frame(
    parent_frame: usize,
    instance_start: usize,
    timeline_len: usize,
    loop_mode: LoopMode,
    first_frame: usize,
) -> usize {
    let len = timeline_len.max(1);
    let frame = first_frame.saturating_add(parent_frame.saturating_sub(instance_start));
    match loop_mode {
        LoopMode::Loop => frame % len,
        LoopMode::PlayOnce => frame.min(len - 1),
        LoopMode::SingleFrame => first_frame.min(len - 1),
    }
}

fn same_movie_clip_instance(
    element: &TimelineElement,
    name: &str,
    instance_name: &str,
    occurrence: usize,
) -> bool {
    matches!(
        element,
        TimelineElement::Symbol {
            name: candidate_name,
            instance_name: candidate_instance,
            occurrence: candidate_occurrence,
            kind: SymbolKind::MovieClip,
            ..
        } if candidate_name == name
            && candidate_instance == instance_name
            && *candidate_occurrence == occurrence
    )
}

/// Find when this MovieClip instance first appeared on the current layer. A FlxAnimate
/// export can write the same instance as adjacent short keyframes; don't reset its playhead
/// merely because the parent timeline emitted another keyframe for it.
fn movie_clip_instance_start(
    layer: &TimelineLayer,
    current_keyframe_start: usize,
    name: &str,
    instance_name: &str,
    occurrence: usize,
) -> usize {
    let mut instance_start = current_keyframe_start;

    loop {
        let previous = layer
            .keyframes
            .iter()
            .filter(|key| {
                key.start < instance_start
                    && key.start.saturating_add(key.duration) == instance_start
            })
            .max_by_key(|key| key.start);

        let Some(previous) = previous else {
            break;
        };

        if previous
            .elements
            .iter()
            .any(|element| same_movie_clip_instance(element, name, instance_name, occurrence))
        {
            instance_start = previous.start;
        } else {
            break;
        }
    }

    instance_start
}

fn number(value: &Value, key: &str, fallback: f32) -> f32 {
    value[key]
        .as_f64()
        .map(|number| number as f32)
        .filter(|number| number.is_finite())
        .unwrap_or(fallback)
}

fn number_at(values: &[Value], index: usize, fallback: f32) -> f32 {
    values
        .get(index)
        .and_then(Value::as_f64)
        .map(|number| number as f32)
        .filter(|number| number.is_finite())
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;

    use serde_json::Value;

    use super::{
        Affine2, AtlasSprite, FlxAnimateAtlas, Keyframe, LoopMode, ParsedFlxAnimate, SymbolKind,
        Timeline, TimelineElement, TimelineLayer, graphic_local_frame, instance_frame,
        movie_clip_instance_start, movie_clip_local_frame, parse_export, parse_export_many,
        parse_timeline,
    };

    #[test]
    fn results_exports_keep_intro_and_loop_frame_labels() {
        for path in [
            "assets/images/resultScreen/results-pico/resultsPERFECT/Animation.json",
            "assets/images/resultScreen/results-bf/resultsPERFECT/bed/Animation.json",
        ] {
            let raw = fs::read_to_string(path).expect("Results Animation.json should exist");
            let animation: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
                .expect("Results Animation.json should be valid JSON");
            let timeline =
                parse_timeline(&animation["AN"]["TL"]).expect("Results root timeline should parse");

            assert_eq!(timeline.labels.get("INTRO"), Some(&0));
            assert!(timeline.labels.contains_key("LOOP START"));
        }
    }

    fn parse_character(folder: &str) -> ParsedFlxAnimate {
        let root = format!("assets/images/characters/{folder}");
        let animation_raw = fs::read_to_string(format!("{root}/Animation.json"))
            .expect("Animation.json should be present");
        let animation: Value = serde_json::from_str(animation_raw.trim_start_matches('\u{feff}'))
            .expect("Animation.json should be valid JSON");
        let spritemap_raw = fs::read_to_string(format!("{root}/spritemap1.json"))
            .expect("spritemap1.json should be present");
        let spritemap: Value = serde_json::from_str(spritemap_raw.trim_start_matches('\u{feff}'))
            .expect("spritemap1.json should be valid JSON");
        parse_export(&animation, &spritemap).expect("FlxAnimate export should parse")
    }

    fn assert_timeline_references_exist(
        timeline: &Timeline,
        symbols: &std::collections::HashMap<String, Timeline>,
        sprites: &std::collections::HashMap<String, AtlasSprite>,
        visited: &mut HashSet<String>,
    ) {
        for layer in &timeline.layers {
            for keyframe in &layer.keyframes {
                for element in &keyframe.elements {
                    match element {
                        TimelineElement::Symbol { name, .. } => {
                            assert!(
                                symbols.contains_key(name),
                                "export references missing symbol: {name}"
                            );
                            if visited.insert(name.clone()) {
                                assert_timeline_references_exist(
                                    &symbols[name],
                                    symbols,
                                    sprites,
                                    visited,
                                );
                            }
                        }
                        TimelineElement::AtlasSprite { name, .. } => {
                            assert!(
                                sprites.contains_key(name),
                                "export references missing atlas sprite: {name}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pico_blazin_animate_export_has_nested_symbols_and_atlas_sprites() {
        let data = parse_character("picoBlazin");
        assert!(data.root.frame_count >= 379);
        assert!(data.symbols.len() >= 80);
        assert!(data.sprites.len() >= 120);
        assert!(data.symbols.contains_key("Pico fighting stance idle"));
        assert!(data.sprites.contains_key("0079"));
        assert!(data.stage_instance.is_some());
        assert_timeline_references_exist(
            &data.root,
            &data.symbols,
            &data.sprites,
            &mut HashSet::new(),
        );
    }

    #[test]
    fn darnell_blazin_animate_export_has_nested_symbols_and_atlas_sprites() {
        let data = parse_character("darnellBlazin");
        assert!(data.root.frame_count >= 89);
        assert!(data.symbols.len() >= 90);
        assert!(data.sprites.len() >= 90);
        assert!(data.symbols.contains_key("Idle Fight Darnell"));
        assert!(data.stage_instance.is_some());
        assert_timeline_references_exist(
            &data.root,
            &data.symbols,
            &data.sprites,
            &mut HashSet::new(),
        );
    }

    #[test]
    fn blazin_character_json_animations_use_valid_root_timeline_indices() {
        for (config_path, folder) in [
            ("assets/characters/pico-blazin.json", "picoBlazin"),
            ("assets/characters/darnell-blazin.json", "darnellBlazin"),
        ] {
            let config_raw =
                fs::read_to_string(config_path).expect("Blazin character config should exist");
            let config: Value = serde_json::from_str(config_raw.trim_start_matches('\u{feff}'))
                .expect("Blazin character config should be valid JSON");
            let data = parse_character(folder);
            let animations = config["animations"]
                .as_array()
                .expect("character should define animations");

            assert!(!animations.is_empty());
            for animation in animations {
                let name = animation["anim"].as_str().unwrap_or("<unnamed>");
                let indices = animation["indices"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{name} should define frame indices"));
                assert!(!indices.is_empty(), "{name} has no frames");
                for index in indices {
                    let frame = index.as_u64().expect("frame index must be an integer") as usize;
                    assert!(
                        frame < data.root.frame_count,
                        "{name} references timeline frame {frame}, but root has {} frames",
                        data.root.frame_count
                    );
                }
            }

            let has_graphic = data.symbols.values().any(|timeline| {
                timeline.layers.iter().any(|layer| {
                    layer.keyframes.iter().any(|keyframe| {
                        keyframe.elements.iter().any(|element| {
                            matches!(
                                element,
                                TimelineElement::Symbol {
                                    kind: SymbolKind::Graphic,
                                    ..
                                }
                            )
                        })
                    })
                })
            });
            let has_movie_clip = data.symbols.values().any(|timeline| {
                timeline.layers.iter().any(|layer| {
                    layer.keyframes.iter().any(|keyframe| {
                        keyframe.elements.iter().any(|element| {
                            matches!(
                                element,
                                TimelineElement::Symbol {
                                    kind: SymbolKind::MovieClip,
                                    ..
                                }
                            )
                        })
                    })
                })
            });
            assert!(has_graphic, "{folder} should contain Graphic symbols");
            assert!(has_movie_clip, "{folder} should contain MovieClip symbols");
        }
    }

    #[test]
    fn stage_instance_supplies_the_outer_transform_and_root_playhead() {
        for folder in ["picoBlazin", "darnellBlazin"] {
            let data = parse_character(folder);
            let stage = data
                .stage_instance
                .as_ref()
                .expect("Blazin export should include AN.STI.SI");
            let transform = Affine2::from_instance(stage);
            assert!(transform.a.is_finite() && transform.d.is_finite());
            assert!(transform.tx.is_finite() && transform.ty.is_finite());
            assert_eq!(
                instance_frame(stage, data.root.frame_count - 1, data.root.frame_count),
                data.root.frame_count - 1
            );
        }
    }

    #[test]
    fn all_spritemap_files_keep_their_own_texture_index() {
        let timeline = serde_json::json!({
            "L": [{"FR": [{"I": 0, "DU": 1, "E": []}]}]
        });
        let animation = serde_json::json!({
            "AN": {
                "SN": "root",
                "TL": timeline,
                "STI": {"SI": {
                    "SN": "root",
                    "ST": "G",
                    "FF": 0,
                    "LP": "PO",
                    "M3D": [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 12.0, 34.0, 0.0, 1.0]
                }}
            },
            "SD": {"S": [{
                "SN": "child",
                "TL": {"L": [{"FR": [{"I": 0, "DU": 1, "E": []}]}]}
            }]},
            "MD": {"FRT": 24}
        });
        let maps = vec![
            serde_json::json!({"ATLAS":{"SPRITES":[{"SPRITE":{"name":"first","x":0,"y":0,"w":4,"h":4}}]}}),
            serde_json::json!({"ATLAS":{"SPRITES":[{"SPRITE":{"name":"second","x":1,"y":2,"w":5,"h":6}}]}}),
        ];
        let parsed = parse_export_many(&animation, &maps).expect("multi-atlas export should parse");
        assert_eq!(parsed.sprites["first"].atlas_index, 0);
        assert_eq!(parsed.sprites["second"].atlas_index, 1);
        assert_eq!(
            Affine2::from_instance(parsed.stage_instance.as_ref().unwrap()).tx,
            12.0
        );
    }

    #[test]
    fn root_animation_is_available_as_a_symbol() {
        let animation = serde_json::json!({
            "AN": {
                "SN": "cutsceneMain",
                "TL": {"L": [{"FR": [{"I": 0, "DU": 3, "E": []}]}]}
            },
            "SD": {"S": [{
                "SN": "child",
                "TL": {"L": [{"FR": [{"I": 0, "DU": 1, "E": []}]}]}
            }]},
            "MD": {"FRT": 24}
        });
        let spritemap = serde_json::json!({
            "ATLAS": {"SPRITES": [{"SPRITE": {"name": "first", "x": 0, "y": 0, "w": 4, "h": 4}}]}
        });
        let data = parse_export(&animation, &spritemap).expect("export should parse");
        let atlas = FlxAnimateAtlas {
            textures: Vec::new(),
            data,
        };

        assert_eq!(atlas.symbol_frame_count("cutsceneMain"), Some(3));
        assert_eq!(atlas.symbol_frame_count("CUTSCENEMAIN"), Some(3));
        assert_eq!(atlas.symbol_frame_count("child"), Some(1));
        assert_eq!(atlas.symbol_frame_count("missing"), None);
    }

    #[test]
    fn m3d_object_matrices_and_keyframe_alpha_are_supported() {
        let matrix = Affine2::from_matrix(&serde_json::json!({
            "m00": 2.0, "m01": 3.0, "m10": 4.0, "m11": 5.0, "m30": 6.0, "m31": 7.0
        }));
        assert_eq!(
            (matrix.a, matrix.b, matrix.c, matrix.d, matrix.tx, matrix.ty),
            (2.0, 3.0, 4.0, 5.0, 6.0, 7.0)
        );

        let timeline = parse_timeline(&serde_json::json!({
            "L": [{
                "V": false,
                "FR": [{"I": 0, "DU": 2, "C": {"M": "CA", "AM": 0.5}, "E": []}]
            }]
        }))
        .unwrap();
        assert!(!timeline.layers[0].visible);
        assert!((timeline.layers[0].keyframes[0].alpha - 0.5).abs() < 0.0001);
    }

    #[test]
    fn graphic_symbols_follow_the_parent_keyframe_and_export_loop_mode() {
        assert_eq!(graphic_local_frame(12, 12, 4, 6, LoopMode::Loop), 4);
        assert_eq!(graphic_local_frame(13, 12, 4, 6, LoopMode::Loop), 5);
        assert_eq!(graphic_local_frame(14, 12, 4, 6, LoopMode::Loop), 0);
        assert_eq!(graphic_local_frame(14, 12, 4, 6, LoopMode::PlayOnce), 5);
        assert_eq!(graphic_local_frame(14, 12, 4, 6, LoopMode::SingleFrame), 4);
    }

    #[test]
    fn movie_clip_playhead_survives_consecutive_parent_keyframes_and_resets_after_a_gap() {
        let movie_clip = |name: &str| TimelineElement::Symbol {
            name: name.to_string(),
            instance_name: String::new(),
            occurrence: 0,
            frame: 0,
            kind: SymbolKind::MovieClip,
            loop_mode: LoopMode::Loop,
            transform: Affine2::IDENTITY,
            pivot: [0.0, 0.0],
            alpha: 1.0,
            visible: true,
            reverse: false,
        };
        let layer = TimelineLayer {
            visible: true,
            keyframes: vec![
                Keyframe {
                    start: 0,
                    duration: 2,
                    alpha: 1.0,
                    elements: vec![movie_clip("arm")],
                },
                Keyframe {
                    start: 2,
                    duration: 2,
                    alpha: 1.0,
                    elements: vec![movie_clip("arm")],
                },
                Keyframe {
                    start: 4,
                    duration: 2,
                    alpha: 1.0,
                    elements: Vec::new(),
                },
                Keyframe {
                    start: 6,
                    duration: 2,
                    alpha: 1.0,
                    elements: vec![movie_clip("arm")],
                },
            ],
        };

        let carried = movie_clip_instance_start(&layer, 2, "arm", "", 0);
        assert_eq!(carried, 0);
        assert_eq!(movie_clip_local_frame(3, carried, 5, LoopMode::Loop, 0), 3);
        assert_eq!(movie_clip_local_frame(3, carried, 5, LoopMode::Loop, 2), 0);

        let restarted = movie_clip_instance_start(&layer, 6, "arm", "", 0);
        assert_eq!(restarted, 6);
        assert_eq!(
            movie_clip_local_frame(7, restarted, 5, LoopMode::Loop, 0),
            1
        );
    }
}
