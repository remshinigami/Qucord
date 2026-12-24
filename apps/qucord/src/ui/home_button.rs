//! The Home (Direct Messages) button at the top of the server list:
//! Qucord's logo, drawn by itself with no tile behind it.

use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, Ui};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Qucord's logo (assets/qucord.svg).
const LOGO: &[u8] = include_bytes!("../../assets/qucord.svg");

/// The logo's box in the 40 px slot (Discord's own logo is 24 px inside its
/// tile; with no tile around it the Q can take most of the slot itself).
const LOGO_SIZE: f32 = 36.0;

/// The logo's textures by size in pixels: one per zoom, and the bigger
/// ones the macOS theme's Dock grows it to.
#[derive(Clone, Default)]
struct Textures(Arc<Mutex<HashMap<u32, TextureHandle>>>);

/// The logo `px` pixels square, rasterised the first time it's asked for.
fn logo(ctx: &egui::Context, px: u32) -> Option<TextureHandle> {
    let cache: Textures = ctx.data_mut(|d| d.get_temp_mut_or_default::<Textures>(egui::Id::new("home_logo_textures")).clone());
    let mut textures = cache.0.lock().ok()?;
    if let Some(t) = textures.get(&px) {
        return Some(t.clone());
    }
    let image = egui_extras::image::load_svg_bytes_with_size(LOGO, Some(egui::SizeHint::Size(px, px)))
        .map_err(|e| log::warn!("home logo: {e}"))
        .ok()?;
    let tex = ctx.load_texture(format!("qucord-logo-{px}"), image, TextureOptions::LINEAR);
    textures.insert(px, tex.clone());
    Some(tex)
}

/// The size the logo is drawn at, in pixels: `scale` (how much the Dock
/// grows the slot) in quarter steps, so the few sizes it passes through are
/// each rasterised once and never scaled up.
fn logo_px(pixels_per_point: f32, scale: f32) -> u32 {
    (LOGO_SIZE * pixels_per_point * super::dock::sharp_step(scale)).round().max(1.0) as u32
}

/// Paint the Home logo centred on `rest` (as laid out; the Dock's transform,
/// if any, is applied around this), drawn `scale` times its size.
pub fn paint(ui: &Ui, rest: Rect, scale: f32) {
    let Some(tex) = logo(ui.ctx(), logo_px(ui.ctx().pixels_per_point(), scale)) else { return };
    let r = ui.painter().round_rect_to_pixels(Rect::from_center_size(rest.center(), egui::vec2(LOGO_SIZE, LOGO_SIZE)));
    ui.painter().image(tex.id(), r, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

/// Paint the same logo centred on `center`, `size` points square (the login
/// card shows it larger than the server list's slot).
pub(crate) fn paint_logo(ui: &Ui, center: egui::Pos2, size: f32) {
    let px = (size * ui.ctx().pixels_per_point()).round().max(1.0) as u32;
    let Some(tex) = logo(ui.ctx(), px) else { return };
    let r = ui.painter().round_rect_to_pixels(Rect::from_center_size(center, egui::vec2(size, size)));
    ui.painter().image(tex.id(), r, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whole sizes per zoom, quarter steps while the Dock grows it, never
    /// smaller than drawn.
    #[test]
    fn logo_sizes() {
        assert_eq!(logo_px(1.0, 1.0), 36);
        assert_eq!(logo_px(1.25, 1.0), 45);
        assert_eq!(logo_px(1.0, 1.1), 45);
        assert_eq!(logo_px(1.0, 1.5), 54);
        assert_eq!(logo_px(2.0, 1.5), 108);
        for s in [1.0, 1.01, 1.2, 1.26, 1.49, 1.5] {
            assert!(logo_px(1.5, s) as f32 >= 36.0 * 1.5 * s - 0.5, "{s}");
        }
    }

    /// The logo rasterises: blue-violet Q with its transparent centre hole
    /// and transparent corners.
    #[test]
    fn logo_rasterises() {
        let img = egui_extras::image::load_svg_bytes_with_size(LOGO, Some(egui::SizeHint::Size(48, 48))).unwrap();
        assert_eq!(img.size, [48, 48]);
        let at = |x: usize, y: usize| img.pixels[y * 48 + x];
        assert_eq!(at(0, 0).a(), 0);
        let face = at(24, 12);
        assert!(face.b() > 230 && face.g() < 140 && face.r() < 130 && face.a() > 250, "{face:?}");
        let hole = at(18, 28);
        assert_eq!(hole.a(), 0, "{hole:?}");
    }
}
