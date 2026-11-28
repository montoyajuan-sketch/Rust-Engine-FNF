#![allow(non_snake_case, dead_code)]

use crate::backend::mod_support;
use macroquad::prelude::*;

/// Returns the normalized horizontal pivot required to rotate a clipped bar
/// segment around the center of the complete bar.
fn normalized_rotation_offset(pivot: f32, segment_start: f32, segment_width: f32) -> f32 {
    if segment_width.abs() <= f32::EPSILON {
        0.0
    } else {
        (pivot - segment_start) / segment_width
    }
}

#[allow(non_snake_case)]
pub struct Bar {
    pub leftBar: Color,
    pub rightBar: Color,
    pub bg: Option<Texture2D>,
    pub percent: f32,
    pub bounds: (f32, f32),
    pub leftToRight: bool,
    pub barCenter: f32,
    pub barWidth: f32,
    pub barHeight: f32,
    pub barOffset: Vec2,
    /// Transform applied to the colored fill.
    pub scale_x: f32,
    pub scale_y: f32,
    pub angle: f32,
    /// The frame texture is a separate Psych healthBarBG-style object.
    pub bg_x: f32,
    pub bg_y: f32,
    pub bg_scale_x: f32,
    pub bg_scale_y: f32,
    pub bg_angle: f32,
    pub bg_alpha: f32,
    pub bg_visible: bool,
    pub x: f32,
    pub y: f32,
    pub alpha: f32,
    pub visible: bool,
    pub enabled: bool,
}

impl Bar {
    pub async fn new(
        image: &str,
        bound_x: f32,
        bound_y: f32,
        left_to_right: bool,
        ui_prefix: &str,
        ui_postfix: &str,
    ) -> Self {
        let mut bar = Self {
            leftBar: WHITE,
            rightBar: BLACK,
            bg: None,
            percent: 0.0,
            bounds: (bound_x, bound_y),
            leftToRight: left_to_right,
            barCenter: 0.0,
            barWidth: 394.0,
            barHeight: 14.0,
            barOffset: vec2(3.0, 3.0),
            scale_x: 1.0,
            scale_y: 1.0,
            angle: 0.0,
            bg_x: 0.0,
            bg_y: 0.0,
            bg_scale_x: 1.0,
            bg_scale_y: 1.0,
            bg_angle: 0.0,
            bg_alpha: 1.0,
            bg_visible: true,
            x: 0.0,
            y: 0.0,
            alpha: 1.0,
            visible: true,
            enabled: true,
        };
        bar.changeImage(image, ui_prefix, ui_postfix).await;
        bar
    }

    pub async fn changeImage(&mut self, image: &str, ui_prefix: &str, ui_postfix: &str) {
        let candidates = [
            format!("assets/images/{ui_prefix}UI/{image}{ui_postfix}.png"),
            format!("assets/images/{ui_prefix}{image}{ui_postfix}.png"),
            format!(
                "assets/images/{ui_prefix}/{image}{uiPostfix}.png",
                uiPostfix = ui_postfix
            ),
            format!("assets/images/{image}{ui_postfix}.png"),
            format!("assets/images/{image}.png"),
        ];

        self.bg = None;
        for candidate in candidates {
            if let Ok(texture) = mod_support::load_texture(&candidate).await {
                texture.set_filter(FilterMode::Linear);
                self.barWidth = (texture.width() - 6.0).max(1.0);
                self.barHeight = (texture.height() - 6.0).max(1.0);
                self.bg = Some(texture);
                break;
            }
        }

        self.updateBar();
    }

    pub fn width(&self) -> f32 {
        self.bg
            .as_ref()
            .map_or(self.barWidth + 6.0, Texture2D::width)
    }

    pub fn height(&self) -> f32 {
        self.bg
            .as_ref()
            .map_or(self.barHeight + 6.0, Texture2D::height)
    }

    pub fn setBounds(&mut self, min: f32, max: f32) {
        self.bounds = (min, max);
    }

    pub fn setColors(&mut self, left: Color, right: Color) {
        self.leftBar = left;
        self.rightBar = right;
    }

    pub fn setPercent(&mut self, value: f32) {
        self.percent = value.clamp(0.0, 100.0);
        self.updateBar();
    }

    pub fn updateValue(&mut self, value: f32) {
        let (min, max) = self.bounds;
        let normalized = if (max - min).abs() < f32::EPSILON {
            0.0
        } else {
            ((value.clamp(min, max) - min) / (max - min)) * 100.0
        };
        self.setPercent(normalized);
    }

    pub fn update(&mut self) {
        if !self.enabled {
            return;
        }
        // The original Bar obtains this value from valueFunction each frame.
        // PlayState calls updateValue with health/songPercent to keep the binding explicit.
        self.updateBar();
    }

    pub fn updateBar(&mut self) {
        let scale_x = self.scale_x.clamp(0.01, 20.0);
        let left_size = if self.leftToRight {
            self.barWidth * (self.percent / 100.0)
        } else {
            self.barWidth * (1.0 - self.percent / 100.0)
        };
        self.barCenter = self.x + (self.barOffset.x + left_size) * scale_x;
    }

    pub fn draw(&mut self) {
        let fill_alpha = self.alpha.clamp(0.0, 1.0);
        let scale_x = self.scale_x.clamp(0.01, 20.0);
        let scale_y = self.scale_y.clamp(0.01, 20.0);

        let width = self.barWidth * scale_x;
        let height = self.barHeight * scale_y;
        let inset_x = self.barOffset.x * scale_x;
        let inset_y = self.barOffset.y * scale_y;
        let fill_x = self.x + inset_x;
        let fill_y = self.y + inset_y;
        let left_size = if self.leftToRight {
            width * (self.percent / 100.0)
        } else {
            width * (1.0 - self.percent / 100.0)
        }
        .clamp(0.0, width);
        let right_size = (width - left_size).max(0.0);

        // Psych's barCenter is the split point plus the inner left padding.
        self.barCenter = fill_x + left_size;

        if self.visible && fill_alpha > 0.0 && height > 0.0 {
            let left_color = Color::new(
                self.leftBar.r,
                self.leftBar.g,
                self.leftBar.b,
                self.leftBar.a * fill_alpha,
            );
            let right_color = Color::new(
                self.rightBar.r,
                self.rightBar.g,
                self.rightBar.b,
                self.rightBar.a * fill_alpha,
            );
            let rotation = self.angle.to_radians();
            let rotation_origin = vec2(fill_x + width * 0.5, fill_y + height * 0.5);

            // Macroquad's DrawRectangleParams.offset is normalized, not pixels.
            // Both halves share one pivot so the seam stays closed while rotating.
            if left_size > 0.0 {
                draw_rectangle_ex(
                    rotation_origin.x,
                    rotation_origin.y,
                    left_size,
                    height,
                    DrawRectangleParams {
                        offset: vec2(
                            normalized_rotation_offset(rotation_origin.x, fill_x, left_size),
                            0.5,
                        ),
                        rotation,
                        color: left_color,
                    },
                );
            }
            if right_size > 0.0 {
                let right_x = fill_x + left_size;
                draw_rectangle_ex(
                    rotation_origin.x,
                    rotation_origin.y,
                    right_size,
                    height,
                    DrawRectangleParams {
                        offset: vec2(
                            normalized_rotation_offset(rotation_origin.x, right_x, right_size),
                            0.5,
                        ),
                        rotation,
                        color: right_color,
                    },
                );
            }
        }

        // Keep the frame/background independently addressable like healthBarBG.
        if self.bg_visible && self.bg_alpha > 0.0 {
            if let Some(bg) = &self.bg {
                let bg_scale_x = self.bg_scale_x.clamp(0.01, 20.0);
                let bg_scale_y = self.bg_scale_y.clamp(0.01, 20.0);
                let tint = Color::new(1.0, 1.0, 1.0, self.bg_alpha.clamp(0.0, 1.0));
                draw_texture_ex(
                    bg,
                    self.bg_x,
                    self.bg_y,
                    tint,
                    DrawTextureParams {
                        dest_size: Some(vec2(
                            self.width() * bg_scale_x,
                            self.height() * bg_scale_y,
                        )),
                        rotation: self.bg_angle.to_radians(),
                        ..Default::default()
                    },
                );
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::normalized_rotation_offset;
    #[test]
    fn split_bar_segments_share_the_same_rotation_pivot() {
        let bar_left = 100.0;
        let bar_width = 400.0;
        let pivot = bar_left + bar_width * 0.5;
        let left_width = 120.0;
        let right_left = bar_left + left_width;
        let right_width = bar_width - left_width;
        let left_offset = normalized_rotation_offset(pivot, bar_left, left_width);
        let right_offset = normalized_rotation_offset(pivot, right_left, right_width);
        // Macroquad subtracts normalized offset * segment size before rotation.
        // Both segments must reconstruct their original top-left at zero rotation.
        assert!((pivot - left_offset * left_width - bar_left).abs() < 0.001);
        assert!((pivot - right_offset * right_width - right_left).abs() < 0.001);
        assert!((bar_left + bar_width * 0.5 - pivot).abs() < 0.001);
    }
    #[test]
    fn empty_bar_segment_has_a_safe_rotation_offset() {
        assert_eq!(normalized_rotation_offset(200.0, 200.0, 0.0), 0.0);
    }
}
