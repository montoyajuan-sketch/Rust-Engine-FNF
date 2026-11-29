use crate::backend::mod_support;
use image::ImageFormat;
use macroquad::prelude::{FilterMode, Texture2D};

/// Psych's fixed Hurt Note palette.
pub const HURT_PALETTE: [[f32; 3]; 3] = [
    [16.0 / 255.0, 16.0 / 255.0, 16.0 / 255.0],
    [1.0, 0.0, 0.0],
    [153.0 / 255.0, 0.0, 34.0 / 255.0],
];

/// Loads a source atlas once, then creates one RGBPalette texture for each lane.
/// Palettes use Psych's three RGB vectors, normalized to the 0..=1 range.
pub fn load_recolored_textures(
    path: &str,
    palettes: &[[[f32; 3]; 3]],
    pixel_amount: usize,
    filter: FilterMode,
) -> Result<Vec<Texture2D>, String> {
    if pixel_amount == 0 {
        return Err("pixel_amount must be at least 1".to_string());
    }

    let encoded = mod_support::read_asset_bytes(path)
        .map_err(|error| format!("No se pudo leer el atlas {path}: {error}"))?;
    let source = image::load_from_memory_with_format(&encoded, ImageFormat::Png)
        .map_err(|error| format!("No se pudo decodificar el atlas {path}: {error}"))?
        .to_rgba8();

    let width = source.width();
    let height = source.height();
    let texture_width = u16::try_from(width)
        .map_err(|_| format!("El ancho del atlas {path} supera el limite de Macroquad"))?;
    let texture_height = u16::try_from(height)
        .map_err(|_| format!("El alto del atlas {path} supera el limite de Macroquad"))?;

    let mut textures = Vec::with_capacity(palettes.len());
    for palette in palettes {
        let bytes = recolor_rgba(
            source.as_raw(),
            width as usize,
            height as usize,
            palette,
            pixel_amount,
        );
        let texture = Texture2D::from_rgba8(texture_width, texture_height, &bytes);
        texture.set_filter(filter);
        textures.push(texture);
    }

    Ok(textures)
}

/// Builds a recolored RGBA atlas without changing its dimensions or alpha.
pub(crate) fn recolor_rgba(
    source: &[u8],
    width: usize,
    height: usize,
    palette: &[[f32; 3]; 3],
    pixel_amount: usize,
) -> Vec<u8> {
    let pixel_amount = pixel_amount.max(1);
    let mut output = vec![0; source.len()];

    for y in 0..height {
        let sample_y = (y / pixel_amount) * pixel_amount;
        for x in 0..width {
            let sample_x = (x / pixel_amount) * pixel_amount;
            let source_index = (sample_y * width + sample_x) * 4;
            let target_index = (y * width + x) * 4;

            let red = source[source_index] as f32 / 255.0;
            let green = source[source_index + 1] as f32 / 255.0;
            let blue = source[source_index + 2] as f32 / 255.0;

            for channel in 0..3 {
                let red_mask = safe_palette_value(palette[0][channel]);
                let green_mask = safe_palette_value(palette[1][channel]);
                let blue_mask = safe_palette_value(palette[2][channel]);
                let mapped =
                    (red * red_mask + green * green_mask + blue * blue_mask).clamp(0.0, 1.0);
                output[target_index + channel] = (mapped * 255.0).round_ties_even() as u8;
            }

            // RGBPalette preserves alpha. Pixel mode samples it from the same
            // top-left source pixel used for the recolored RGB channels.
            output[target_index + 3] = source[source_index + 3];
        }
    }

    output
}

fn safe_palette_value(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::recolor_rgba;

    #[test]
    fn recolor_uses_rgb_palette_vectors_and_preserves_alpha() {
        let source = [255, 0, 0, 37, 0, 255, 0, 91];
        let palette = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

        let result = recolor_rgba(&source, 2, 1, &palette, 1);
        assert_eq!(result, source);
    }

    #[test]
    fn pixel_mode_samples_top_left_rgb_and_alpha_for_each_block() {
        let source = [
            255, 0, 0, 10, 0, 255, 0, 20, 0, 0, 255, 30, 255, 255, 255, 40,
        ];
        let palette = [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];

        let result = recolor_rgba(&source, 2, 2, &palette, 6);
        assert_eq!(
            result,
            [0, 0, 255, 10, 0, 0, 255, 10, 0, 0, 255, 10, 0, 0, 255, 10,]
        );
    }

    #[test]
    fn palette_components_are_clamped_and_non_finite_values_are_safe() {
        let source = [255, 0, 0, 255];
        let palette = [[f32::NAN, 2.0, -1.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]];

        let result = recolor_rgba(&source, 1, 1, &palette, 1);
        assert_eq!(result, [0, 255, 0, 255]);
    }
}
