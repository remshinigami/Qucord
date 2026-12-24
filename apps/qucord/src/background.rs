//! Appearance → Custom Background: a local picture, GIF or video (at most
//! 10 MB) shown behind Qucord. It is painted on the background layer under
//! the theme's translucent gradient surfaces (see `Theme::glass`), so the
//! chat, panels and popups keep the theme's colours and gradients and stay
//! readable; Dim lays a dark scrim over the picture. Decoded once on a
//! thread of its own.

use crate::app::Qucord;
use eframe::egui::{self, Color32, ColorImage, Rect, TextureHandle};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

/// Largest background file accepted (10 MB).
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Moving backgrounds ask for the next frame at most this often (~15 fps).
const FRAME_MS: u64 = 66;

pub enum BgState {
    Off,
    Loading {
        path: String,
        result: Receiver<Result<(Vec<ColorImage>, Vec<u64>), String>>,
    },
    Ready {
        path: String,
        frames: Vec<TextureHandle>,
        /// When each frame ends, in ms from the start of the loop.
        ends_ms: Vec<u64>,
        total_ms: u64,
        moving: bool,
    },
    Failed {
        path: String,
        error: String,
    },
}

impl Default for BgState {
    fn default() -> Self {
        Self::Off
    }
}

impl Qucord {
    /// The custom background is decoded and on screen.
    pub fn custom_background_active(&self) -> bool {
        matches!(self.background, BgState::Ready { .. })
    }

    /// Starts loading (or dropping) the background when the preference
    /// changed, and collects a finished decode. Called once per frame.
    pub fn sync_custom_background(&mut self, ctx: &egui::Context) {
        let wanted = self.prefs.background_image.clone();
        let current = match &self.background {
            BgState::Off => None,
            BgState::Loading { path, .. } | BgState::Ready { path, .. } | BgState::Failed { path, .. } => Some(path.clone()),
        };
        let was_active = self.custom_background_active();
        if wanted != current {
            self.background = match wanted {
                None => BgState::Off,
                Some(path) => self.start_background_load(path),
            };
        }
        let mut done = None;
        if let BgState::Loading { path, result } = &self.background {
            match result.try_recv() {
                Ok(r) => done = Some((path.clone(), r)),
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
                Err(TryRecvError::Disconnected) => done = Some((path.clone(), Err("the background decoder stopped".into()))),
            }
        }
        if let Some((path, result)) = done {
            self.background = match result {
                Ok((frames, ends_ms)) => {
                    let textures: Vec<TextureHandle> = frames
                        .into_iter()
                        .enumerate()
                        .map(|(i, img)| ctx.load_texture(format!("custom-background-{i}"), img, egui::TextureOptions::LINEAR))
                        .collect();
                    let total_ms = ends_ms.last().copied().unwrap_or(0).max(1);
                    let moving = textures.len() > 1 && total_ms > 0;
                    let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    log::info!("background: {name} decoded: {} frame(s), {total_ms} ms", textures.len());
                    BgState::Ready { path, frames: textures, ends_ms, total_ms, moving }
                }
                Err(error) => {
                    log::warn!("background: {error}");
                    BgState::Failed { path, error }
                }
            };
        }
        if was_active != self.custom_background_active() {
            self.apply_theme();
        }
    }

    fn start_background_load(&self, path: String) -> BgState {
        let p = std::path::PathBuf::from(&path);
        match std::fs::metadata(&p) {
            Ok(m) if m.len() > MAX_BYTES => {
                return BgState::Failed { path, error: crate::i18n::tr("The file is over 10 MB.").to_string() };
            }
            Ok(_) => {}
            Err(e) => return BgState::Failed { path, error: e.to_string() },
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        let _ = std::thread::Builder::new().name("qucord-background".into()).spawn(move || {
            let result = (|| -> Result<(Vec<ColorImage>, Vec<u64>), String> {
                let bytes = std::fs::read(&p).map_err(|e| e.to_string())?;
                if bytes.len() as u64 > MAX_BYTES {
                    return Err(crate::i18n::tr("The file is over 10 MB.").to_string());
                }
                crate::net_images::survive_panic("background", || crate::video::local_background_frames(&bytes))
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        BgState::Loading { path, result: rx }
    }

    /// Painted on the background layer before the UI: the current frame,
    /// covered over the window like CSS `background-size: cover`, then the dim
    /// scrim. Asks for a repaint only when the next frame is due.
    pub fn paint_custom_background(&mut self, ctx: &egui::Context) {
        let animate = self.prefs.background_animate && crate::ui::motion::enabled();
        let dim = self.prefs.background_dim.clamp(0.0, 0.85);
        let BgState::Ready { frames, ends_ms, total_ms, moving, .. } = &self.background else { return };
        if frames.is_empty() {
            return;
        }
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        let idx = if *moving && animate && !minimized {
            let t = (ctx.input(|i| i.time) * 1000.0) as u64 % *total_ms;
            let idx = ends_ms.partition_point(|&e| e <= t).min(frames.len() - 1);
            let left = ends_ms[idx].saturating_sub(t).max(FRAME_MS);
            ctx.request_repaint_after(Duration::from_millis(left));
            idx
        } else {
            0
        };
        let picture = &frames[idx];
        let screen = ctx.screen_rect();
        let size = picture.size_vec2();
        if size.x < 1.0 || size.y < 1.0 || screen.width() < 1.0 || screen.height() < 1.0 {
            return;
        }
        let scale = (screen.width() / size.x).max(screen.height() / size.y);
        let shown = egui::vec2(screen.width() / (size.x * scale), screen.height() / (size.y * scale));
        let uv = Rect::from_center_size(egui::pos2(0.5, 0.5), shown);
        let painter = ctx.layer_painter(egui::LayerId::background());
        painter.image(picture.id(), screen, uv, Color32::WHITE);
        if dim > 0.0 {
            painter.rect_filled(screen, 0.0, Color32::from_black_alpha((dim * 255.0).round() as u8));
        }
    }
}
