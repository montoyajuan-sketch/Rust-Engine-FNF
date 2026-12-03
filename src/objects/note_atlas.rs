use std::cmp::Ordering;

use macroquad::prelude::Rect;
use serde_json::Value;

/// One SubTexture entry from Psych Engine's Sparrow atlas XML.
#[derive(Clone, Debug, PartialEq)]
pub struct AtlasFrame {
    pub name: String,
    pub source: Rect,
    pub frame_x: f32,
    pub frame_y: f32,
    pub frame_width: f32,
    pub frame_height: f32,
    /// TexturePacker/Sparrow stores this frame rotated 90 degrees in the atlas.
    pub rotated: bool,
}

#[derive(Clone, Debug, Default)]
pub struct NoteAtlas {
    frames: Vec<AtlasFrame>,
}

impl AtlasFrame {
    /// Matches Psych animation prefixes, including punctuation used by
    /// some stock atlases (for example "BF HEY!!0000"). A suffix containing
    /// whitespace or letters is treated as a different animation, so
    /// "purple" still does not catch "purple hold piece".
    pub fn matches_prefix(&self, prefix: &str) -> bool {
        self.name == prefix
            || self.name.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.chars().all(|character| {
                    character.is_ascii_digit()
                        || (!character.is_ascii_alphanumeric() && !character.is_ascii_whitespace())
                })
            })
    }
}

impl NoteAtlas {
    pub fn from_xml(xml: &str) -> Self {
        let mut frames = Vec::new();

        for fragment in xml.split("<SubTexture").skip(1) {
            let Some(end) = fragment.find("/>") else {
                continue;
            };
            let tag = &fragment[..end];

            let Some(name) = attribute(tag, "name") else {
                continue;
            };
            // Sparrow stores filenames with ".png"; Flixel strips the image
            // extension before matching animation prefixes.
            let name = name.strip_suffix(".png").unwrap_or(name);
            let (Some(x), Some(y), Some(width), Some(height)) = (
                number(tag, "x"),
                number(tag, "y"),
                number(tag, "width"),
                number(tag, "height"),
            ) else {
                continue;
            };

            frames.push(AtlasFrame {
                name: name.to_string(),
                source: Rect::new(x, y, width, height),
                frame_x: number(tag, "frameX").unwrap_or(0.0),
                frame_y: number(tag, "frameY").unwrap_or(0.0),
                frame_width: number(tag, "frameWidth").unwrap_or(width),
                frame_height: number(tag, "frameHeight").unwrap_or(height),
                rotated: attribute(tag, "rotated").is_some_and(|value| value == "true"),
            });
        }

        sort_frames(&mut frames);
        Self { frames }
    }

    /// Psych Paths.getPackerAtlas() fallback for Sparrow-style sprite-sheet
    /// packer text files. Lines use: "frame name = x y width height".
    pub fn from_packer_txt(text: &str) -> Self {
        let mut frames = Vec::new();
        for line in text.lines() {
            let Some((name, coordinates)) = line.split_once('=') else {
                continue;
            };
            let values: Vec<f32> = coordinates
                .split_whitespace()
                .filter_map(|value| value.parse::<f32>().ok())
                .collect();
            if values.len() < 4 || name.trim().is_empty() {
                continue;
            }

            let (x, y, width, height) = (values[0], values[1], values[2], values[3]);
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            frames.push(AtlasFrame {
                name: name.trim().to_string(),
                source: Rect::new(x, y, width, height),
                frame_x: 0.0,
                frame_y: 0.0,
                frame_width: width,
                frame_height: height,
                rotated: false,
            });
        }
        sort_frames(&mut frames);
        Self { frames }
    }

    /// Psych Paths.getAtlas() also accepts TexturePacker JSON atlases.
    pub fn from_texture_packer_json(text: &str) -> Self {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return Self::default();
        };
        let mut frames = Vec::new();

        if let Some(entries) = value["frames"].as_object() {
            for (name, entry) in entries {
                if let Some(frame) = texture_packer_frame(name, entry) {
                    frames.push(frame);
                }
            }
        } else if let Some(entries) = value["frames"].as_array() {
            for entry in entries {
                let Some(name) = entry["filename"]
                    .as_str()
                    .or_else(|| entry["name"].as_str())
                else {
                    continue;
                };
                if let Some(frame) = texture_packer_frame(name, entry) {
                    frames.push(frame);
                }
            }
        }

        sort_frames(&mut frames);
        Self { frames }
    }

    /// Matches Psych animation prefixes, including punctuation used by
    /// some stock atlases (for example "BF HEY!!0000"). A suffix containing
    /// whitespace or letters is treated as a different animation, so
    /// "purple" still does not catch "purple hold piece".
    pub fn frames_by_prefix(&self, prefix: &str) -> Vec<&AtlasFrame> {
        let mut matched: Vec<&AtlasFrame> = self
            .frames
            .iter()
            .filter(|frame| frame.matches_prefix(prefix))
            .collect();

        matched.sort_by_key(|frame| trailing_number(&frame.name));
        matched
    }

    /// Builds an atlas from frames that are already in display order. Used by
    /// Psych-style grid graphics and multi-image frame lists.
    pub fn frames(&self) -> &[AtlasFrame] {
        &self.frames
    }

    pub fn frame(&self, prefix: &str, index: usize) -> Option<&AtlasFrame> {
        self.frames_by_prefix(prefix).into_iter().nth(index)
    }

    /// Returns a frame by its position in the atlas frame array. Psych's
    /// `addAnimation(obj, name, frames)` uses these zero-based indices.
    pub fn frame_at(&self, index: usize) -> Option<&AtlasFrame> {
        self.frames.get(index)
    }

    /// Returns the animation prefix of the first frame in a Sparrow atlas.
    pub fn first_prefix(&self) -> Option<String> {
        self.frames.first().map(|frame| {
            frame
                .name
                .trim_end_matches(|ch: char| ch.is_ascii_digit())
                .to_string()
        })
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }
}

fn sort_frames(frames: &mut [AtlasFrame]) {
    frames.sort_by(|a, b| {
        let prefix_a = trailing_number(&a.name);
        let prefix_b = trailing_number(&b.name);
        match prefix_a.cmp(&prefix_b) {
            Ordering::Equal => a.name.cmp(&b.name),
            other => other,
        }
    });
}

fn texture_packer_frame(name: &str, entry: &Value) -> Option<AtlasFrame> {
    let frame = entry.get("frame").unwrap_or(entry);
    let x = json_number(frame, "x")?;
    let y = json_number(frame, "y")?;
    let width = json_number(frame, "w")?;
    let height = json_number(frame, "h")?;
    if width <= 0.0 || height <= 0.0 {
        return None;
    }

    let sprite_source = entry.get("spriteSourceSize");
    let source_size = entry.get("sourceSize");
    let frame_x = sprite_source
        .and_then(|value| json_number(value, "x"))
        .unwrap_or(0.0);
    let frame_y = sprite_source
        .and_then(|value| json_number(value, "y"))
        .unwrap_or(0.0);
    let frame_width = source_size
        .and_then(|value| json_number(value, "w"))
        .unwrap_or(width);
    let frame_height = source_size
        .and_then(|value| json_number(value, "h"))
        .unwrap_or(height);

    Some(AtlasFrame {
        name: name.to_string(),
        source: Rect::new(x, y, width, height),
        // TexturePacker stores the trim origin as a positive inset; Flixel's
        // frame offsets are negative values relative to the source frame.
        frame_x: -frame_x,
        frame_y: -frame_y,
        frame_width,
        frame_height,
        rotated: entry["rotated"].as_bool().unwrap_or(false),
    })
}

fn json_number(value: &Value, key: &str) -> Option<f32> {
    value[key].as_f64().map(|number| number as f32)
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(&tag[start..end])
}

fn number(tag: &str, name: &str) -> Option<f32> {
    attribute(tag, name)?.parse().ok()
}

pub(crate) fn trailing_number(name: &str) -> u32 {
    let digits: String = name
        .chars()
        .rev()
        .take_while(|character| character.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse().unwrap_or(0)
}

/// Loads the stock Psych atlas metadata from the local assets folder. The image
/// itself remains a regular texture, while this XML supplies every frame
/// rectangle. Assets are intentionally not bundled in the source repository.
pub fn default_note_atlas() -> NoteAtlas {
    let xml =
        std::fs::read_to_string("assets/images/noteSkins/NOTE_assets.xml").unwrap_or_default();
    NoteAtlas::from_xml(&xml)
}

#[cfg(test)]
mod tests {
    use super::NoteAtlas;

    fn stock_atlas() -> Option<NoteAtlas> {
        let xml = std::fs::read_to_string("assets/images/noteSkins/NOTE_assets.xml").ok()?;
        Some(NoteAtlas::from_xml(&xml))
    }

    #[test]
    fn stock_atlas_parses_every_subtexture_and_trimmed_frame() {
        let Some(atlas) = stock_atlas() else {
            return;
        };

        assert!(atlas.len() >= 40);
        let confirm = atlas.frame("left confirm", 0).unwrap();
        assert_eq!(confirm.frame_x, -3.0);
        assert_eq!(confirm.frame_y, -4.0);
        assert_eq!(confirm.frame_width, 225.0);
        assert_eq!(confirm.frame_height, 228.0);
    }

    #[test]
    fn animation_prefix_accepts_punctuation_before_frame_numbers() {
        let atlas = NoteAtlas::from_xml(
            r#"<TextureAtlas>
                <SubTexture name="BF HEY!!0000" x="0" y="0" width="10" height="10"/>
                <SubTexture name="BF HEY!!0001" x="10" y="0" width="10" height="10"/>
                <SubTexture name="purple hold piece0000" x="20" y="0" width="10" height="10"/>
            </TextureAtlas>"#,
        );

        assert_eq!(atlas.frames_by_prefix("BF HEY").len(), 2);
        assert_eq!(atlas.frames_by_prefix("purple").len(), 0);
        assert_eq!(atlas.frames_by_prefix("purple hold piece").len(), 1);
    }

    #[test]
    fn every_lane_has_a_head_and_both_sustain_sprites() {
        let Some(atlas) = stock_atlas() else {
            return;
        };
        for color in ["purple", "blue", "green", "red"] {
            assert_eq!(atlas.frames_by_prefix(color).len(), 1, "{color} head");
            assert_eq!(
                atlas.frames_by_prefix(&format!("{color} hold piece")).len(),
                1,
                "{color} hold body"
            );
            assert_eq!(
                atlas.frames_by_prefix(&format!("{color} hold end")).len(),
                1,
                "{color} hold end"
            );
        }
    }

    #[test]
    fn all_receptor_animations_keep_their_xml_frames_in_order() {
        let Some(atlas) = stock_atlas() else {
            return;
        };
        for direction in ["left", "down", "up", "right"] {
            assert_eq!(
                atlas
                    .frames_by_prefix(&format!("arrow{}", direction.to_uppercase()))
                    .len(),
                1,
                "{direction} static"
            );
            assert_eq!(
                atlas.frames_by_prefix(&format!("{direction} press")).len(),
                4,
                "{direction} pressed"
            );
            assert_eq!(
                atlas
                    .frames_by_prefix(&format!("{direction} confirm"))
                    .len(),
                4,
                "{direction} confirm"
            );
        }
    }

    #[test]
    fn sprite_sheet_packer_txt_loads_spirit_frames() {
        let atlas = NoteAtlas::from_packer_txt(
            r#"idle spirit_0 = 0 1028 128 128
spirit down_0 = 0 0 256 256
left_0 = 516 1029 128 128"#,
        );
        assert_eq!(atlas.frames_by_prefix("idle spirit_").len(), 1);
        assert_eq!(atlas.frames_by_prefix("spirit down_").len(), 1);
        assert_eq!(atlas.frames_by_prefix("left_").len(), 1);
        assert_eq!(atlas.frame("idle spirit_", 0).unwrap().source.w, 128.0);
    }

    #[test]
    fn texture_packer_json_loads_trimmed_frames() {
        let json = r#"{
            "frames": {
                "Pico Idle0": {
                    "frame": {"x": 12, "y": 24, "w": 80, "h": 90},
                    "spriteSourceSize": {"x": 5, "y": 7, "w": 80, "h": 90},
                    "sourceSize": {"w": 100, "h": 120}
                }
            }
        }"#;
        let atlas = NoteAtlas::from_texture_packer_json(json);
        let frame = atlas.frame("Pico Idle", 0).unwrap();
        assert_eq!(frame.source.x, 12.0);
        assert_eq!(frame.frame_x, -5.0);
        assert_eq!(frame.frame_y, -7.0);
        assert_eq!(frame.frame_width, 100.0);
        assert_eq!(frame.frame_height, 120.0);
    }
}
