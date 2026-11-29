#![allow(non_snake_case, dead_code)]

use macroquad::prelude::*;

/// A lightweight text version of `HudPopup`, used by Simple Rating Popups and
/// by Miss Rating when no `miss` sprite is available.
pub struct HudTextPopup {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub velocity: Vec2,
    pub acceleration: Vec2,
    pub scale: f32,
    pub alpha: f32,
    pub startDelay: f32,
    pub fadeDuration: f32,
    pub fadeElapsed: f32,
    pub size: u16,
    pub color: Color,
}

impl HudTextPopup {
    pub fn new(text: &str, x: f32, y: f32, size: u16) -> Self {
        Self {
            text: text.to_string(),
            x,
            y,
            velocity: Vec2::ZERO,
            acceleration: Vec2::ZERO,
            scale: 1.0,
            alpha: 1.0,
            startDelay: 0.0,
            fadeDuration: 0.2,
            fadeElapsed: 0.0,
            size,
            color: WHITE,
        }
    }

    pub fn update(&mut self, elapsed: f32) -> bool {
        self.velocity += self.acceleration * elapsed;
        self.x += self.velocity.x * elapsed;
        self.y += self.velocity.y * elapsed;

        if self.startDelay > 0.0 {
            let consumed = elapsed.min(self.startDelay);
            self.startDelay -= consumed;
            let remaining = elapsed - consumed;
            self.fadeElapsed += remaining;
        } else {
            self.fadeElapsed += elapsed;
        }

        if self.fadeDuration <= 0.0 {
            self.alpha = 0.0;
            return false;
        }
        if self.fadeElapsed > 0.0 {
            self.alpha = (1.0 - self.fadeElapsed / self.fadeDuration).clamp(0.0, 1.0);
        }
        self.fadeElapsed < self.fadeDuration
    }

    pub fn draw(&self, font: Option<&Font>) {
        if self.alpha <= 0.0 || self.text.is_empty() {
            return;
        }

        let line_height = self.size as f32 * self.scale + 2.0;
        let lines = self.text.lines().count().max(1) as f32;
        let top = self.y - (lines * line_height) * 0.5 + self.size as f32 * self.scale;
        let outline = Color::new(0.0, 0.0, 0.0, self.alpha);
        let text_color = Color::new(
            self.color.r,
            self.color.g,
            self.color.b,
            self.color.a * self.alpha,
        );
        let border = 1.5;

        for (index, line) in self.text.lines().enumerate() {
            let dimensions = measure_text(line, font, self.size, self.scale);
            let x = self.x - dimensions.width * 0.5;
            let y = top + index as f32 * line_height;
            for (dx, dy) in [(-border, 0.0), (border, 0.0), (0.0, -border), (0.0, border)] {
                draw_text_ex(
                    line,
                    x + dx,
                    y + dy,
                    TextParams {
                        font,
                        font_size: self.size,
                        font_scale: self.scale,
                        color: outline,
                        ..Default::default()
                    },
                );
            }
            draw_text_ex(
                line,
                x,
                y,
                TextParams {
                    font,
                    font_size: self.size,
                    font_scale: self.scale,
                    color: text_color,
                    ..Default::default()
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::HudTextPopup;
    use macroquad::prelude::vec2;

    #[test]
    fn text_popup_moves_and_fades() {
        let mut popup = HudTextPopup::new("SICK!", 0.0, 0.0, 24);
        popup.velocity = vec2(10.0, -10.0);
        popup.acceleration = vec2(0.0, 0.0);
        popup.fadeDuration = 1.0;
        popup.update(0.25);
        assert!(popup.x > 0.0);
        assert!(popup.y < 0.0);
        assert!(popup.alpha < 1.0);
        assert!(!popup.update(1.0));
    }
}
