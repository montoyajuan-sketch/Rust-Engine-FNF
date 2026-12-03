//! Fixed 1280x720 logical canvas with an aspect-preserving viewport.
//!
//! All game coordinates are authored in Psych's 16:9 space. The viewport
//! expands or letterboxes when the OS window is resized, without changing
//! gameplay coordinates or stretching sprites.
use macroquad::prelude::{Camera2D, Rect, mouse_position, screen_height, screen_width, set_camera};

pub const CANVAS_WIDTH: f32 = 1280.0;
pub const CANVAS_HEIGHT: f32 = 720.0;

pub fn viewport_for(screen_w: f32, screen_h: f32) -> (i32, i32, i32, i32) {
    let screen_w = screen_w.max(1.0);
    let screen_h = screen_h.max(1.0);
    let scale = (screen_w / CANVAS_WIDTH).min(screen_h / CANVAS_HEIGHT);
    let viewport_w = (CANVAS_WIDTH * scale).round().max(1.0) as i32;
    let viewport_h = (CANVAS_HEIGHT * scale).round().max(1.0) as i32;
    let x = ((screen_w as i32 - viewport_w) / 2).max(0);
    let y = ((screen_h as i32 - viewport_h) / 2).max(0);
    (x, y, viewport_w, viewport_h)
}

pub fn current_viewport() -> (i32, i32, i32, i32) {
    viewport_for(screen_width(), screen_height())
}

/// Converts the OS pointer position into the fixed 1280x720 game canvas.
pub fn canvas_mouse_position() -> (f32, f32) {
    let (view_x, view_y, view_width, view_height) = current_viewport();
    let (mouse_x, mouse_y) = mouse_position();
    let scale_x = CANVAS_WIDTH / view_width.max(1) as f32;
    let scale_y = CANVAS_HEIGHT / view_height.max(1) as f32;
    (
        (mouse_x - view_x as f32) * scale_x,
        (mouse_y - view_y as f32) * scale_y,
    )
}

pub fn apply_viewport(camera: &mut Camera2D) {
    camera.viewport = Some(current_viewport());
}

pub fn set_canvas_camera() {
    let mut camera = Camera2D::from_display_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
    // The virtual game uses Flixel's top-left origin; invert Macroquad's Y axis.
    camera.zoom.y = -camera.zoom.y;
    apply_viewport(&mut camera);
    set_camera(&camera);
}

#[cfg(test)]
mod tests {
    use super::{CANVAS_HEIGHT, CANVAS_WIDTH, viewport_for};

    #[test]
    fn viewport_keeps_the_original_16_9_canvas_without_distortion() {
        assert_eq!(viewport_for(1280.0, 720.0), (0, 0, 1280, 720));
        assert_eq!(viewport_for(2560.0, 1080.0), (320, 0, 1920, 1080));
        assert_eq!(viewport_for(1080.0, 1920.0), (0, 656, 1080, 608));
    }

    #[test]
    fn viewport_is_centered_and_never_exceeds_the_window() {
        let (x, y, width, height) = viewport_for(1024.0, 768.0);
        assert_eq!((x, y, width, height), (0, 96, 1024, 576));
        assert!(width <= 1024 && height <= 768);
        assert!((width as f32 / height as f32 - CANVAS_WIDTH / CANVAS_HEIGHT).abs() < 0.002);
    }

    #[test]
    fn invalid_window_dimensions_still_produce_a_safe_viewport() {
        let (_, _, width, height) = viewport_for(0.0, 0.0);
        assert!(width > 0 && height > 0);
    }
}
