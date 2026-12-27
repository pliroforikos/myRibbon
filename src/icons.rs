use crate::config::AppEntry;
use crate::win_shell;
use egui::{Color32, ColorImage, Painter, Pos2, Rect, Stroke, TextureHandle, TextureOptions};
use std::collections::HashMap;

struct CachedEntry {
    cache_key: String,
    texture: TextureHandle,
}

#[derive(Default)]
pub struct IconCache {
    textures: HashMap<u64, CachedEntry>,
}

impl IconCache {
    pub fn get_or_load(&mut self, ctx: &egui::Context, entry: &AppEntry) -> TextureHandle {
        let key = format!(
            "{}|{}|{}",
            entry.path,
            entry.custom_icon_path.as_deref().unwrap_or(""),
            entry.name
        );

        if let Some(existing) = self.textures.get(&entry.id) {
            if existing.cache_key == key {
                return existing.texture.clone();
            }
        }

        let color_image = load_color_image(entry);
        let tex_name = format!("app_icon_{}", entry.id);
        let texture = ctx.load_texture(tex_name, color_image, TextureOptions::LINEAR);

        self.textures.insert(
            entry.id,
            CachedEntry {
                cache_key: key,
                texture: texture.clone(),
            },
        );
        texture
    }

    pub fn invalidate(&mut self, id: u64) {
        self.textures.remove(&id);
    }

    pub fn retain_ids(&mut self, ids: &[u64]) {
        self.textures.retain(|id, _| ids.contains(id));
    }
}

fn load_color_image(entry: &AppEntry) -> ColorImage {
    if let Some(extracted) =
        win_shell::load_app_icon(&entry.path, entry.custom_icon_path.as_deref())
    {
        if extracted.width > 0
            && extracted.height > 0
            && extracted.rgba.len() == extracted.width * extracted.height * 4
        {
            return if extracted.is_premultiplied {
                ColorImage::from_rgba_premultiplied(
                    [extracted.width, extracted.height],
                    &extracted.rgba,
                )
            } else {
                ColorImage::from_rgba_unmultiplied(
                    [extracted.width, extracted.height],
                    &extracted.rgba,
                )
            };
        }
    }

    generate_fallback_squircle_icon(&entry.name)
}

/// Generate a sleek gradient rounded-square fallback icon when a file has no readable icon.
fn generate_fallback_squircle_icon(name: &str) -> ColorImage {
    let size = 96usize;
    let mut pixels = vec![0u8; size * size * 4];

    // Deterministic pleasant hue from name
    let hash: u32 = name
        .bytes()
        .fold(2166136261u32, |acc, b| acc.wrapping_mul(16777619) ^ (b as u32));
    let palette: [([u8; 3], [u8; 3]); 6] = [
        ([37, 99, 235], [96, 165, 250]),   // Blue
        ([124, 58, 237], [192, 132, 252]), // Purple
        ([5, 150, 105], [52, 211, 153]),   // Emerald
        ([217, 119, 6], [251, 191, 36]),   // Amber
        ([225, 29, 72], [251, 113, 133]),  // Rose
        ([8, 145, 178], [56, 189, 248]),   // Cyan
    ];
    let (c_bot, c_top) = palette[(hash as usize) % palette.len()];

    let s = size as f32;
    let pad = 6.0;
    let r = 20.0;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            let dx = (fx - s * 0.5).abs() - (s * 0.5 - pad - r);
            let dy = (fy - s * 0.5).abs() - (s * 0.5 - pad - r);
            let dist = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - r;

            let alpha = (0.5 - dist).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }

            let t = 1.0 - (fy / s);
            let red = (c_bot[0] as f32 * (1.0 - t) + c_top[0] as f32 * t) as u8;
            let grn = (c_bot[1] as f32 * (1.0 - t) + c_top[1] as f32 * t) as u8;
            let blu = (c_bot[2] as f32 * (1.0 - t) + c_top[2] as f32 * t) as u8;

            // Subtle white inner dot/circle badge
            let cx = fx - s * 0.5;
            let cy = fy - s * 0.5;
            let inner = cx.hypot(cy);
            let ring = (1.0 - ((inner - 16.0).abs() - 3.0).clamp(0.0, 1.0)) * 0.85;

            let idx = (y * size + x) * 4;
            pixels[idx] = (red as f32 * (1.0 - ring) + 255.0 * ring) as u8;
            pixels[idx + 1] = (grn as f32 * (1.0 - ring) + 255.0 * ring) as u8;
            pixels[idx + 2] = (blu as f32 * (1.0 - ring) + 255.0 * ring) as u8;
            pixels[idx + 3] = (alpha * 255.0) as u8;
        }
    }

    ColorImage::from_rgba_unmultiplied([size, size], &pixels)
}

/// Generate the taskbar & window icon for myRibbon itself.
pub fn generate_window_icon() -> egui::IconData {
    let size = 64usize;
    let mut rgba = vec![0u8; size * size * 4];
    let s = size as f32;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Rounded squircle background
            let pad = 3.0;
            let r = 14.0;
            let dx = (fx - s * 0.5).abs() - (s * 0.5 - pad - r);
            let dy = (fy - s * 0.5).abs() - (s * 0.5 - pad - r);
            let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
            let alpha = (0.5 - dist).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }

            let t = fy / s;
            let mut red = (30.0 * (1.0 - t) + 15.0 * t) as f32;
            let mut grn = (64.0 * (1.0 - t) + 23.0 * t) as f32;
            let mut blu = (175.0 * (1.0 - t) + 62.0 * t) as f32;

            // Mini dock pill near the bottom
            let ddx = (fx - s * 0.5).abs() - 16.0;
            let ddy = (fy - 44.0).abs() - 4.0;
            let ddist = ddx.max(0.0).hypot(ddy.max(0.0)) + ddx.max(ddy).min(0.0) - 5.0;
            let pill_a = (0.5 - ddist).clamp(0.0, 1.0) * 0.35;
            red = red * (1.0 - pill_a) + 255.0 * pill_a;
            grn = grn * (1.0 - pill_a) + 255.0 * pill_a;
            blu = blu * (1.0 - pill_a) + 255.0 * pill_a;

            // Three colorful macOS-style mini app dots inside the dock
            let dots: [(f32, f32, f32, [f32; 3]); 3] = [
                (20.0, 38.0, 5.2, [56.0, 189.0, 248.0]),
                (32.0, 35.0, 6.2, [168.0, 85.0, 247.0]),
                (44.0, 38.0, 5.2, [52.0, 211.0, 153.0]),
            ];
            for (cx, cy, rad, col) in dots {
                let d = (fx - cx).hypot(fy - cy) - rad;
                let a = (0.5 - d).clamp(0.0, 1.0);
                if a > 0.0 {
                    red = red * (1.0 - a) + col[0] * a;
                    grn = grn * (1.0 - a) + col[1] * a;
                    blu = blu * (1.0 - a) + col[2] * a;
                }
            }

            let idx = (y * size + x) * 4;
            rgba[idx] = red.clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = grn.clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = blu.clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = (alpha * 255.0) as u8;
        }
    }

    egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}

// ============================================================================
// Crisp Vector Icons for the Dock Control Buttons
// ============================================================================

pub fn paint_drag_grip(painter: &Painter, rect: Rect, horizontal_dock: bool, color: Color32) {
    let center = rect.center();
    let r = 1.55;
    let step = 5.0;
    if horizontal_dock {
        // 2 columns x 3 rows of subtle grip dots
        for col in [-0.5f32, 0.5] {
            for row in [-1.0f32, 0.0, 1.0] {
                let p = Pos2::new(center.x + col * step, center.y + row * step);
                painter.circle_filled(p, r, color);
            }
        }
    } else {
        // 3 columns x 2 rows of subtle grip dots
        for col in [-1.0f32, 0.0, 1.0] {
            for row in [-0.5f32, 0.5] {
                let p = Pos2::new(center.x + col * step, center.y + row * step);
                painter.circle_filled(p, r, color);
            }
        }
    }
}

/// Sliders / Settings & Theme customization glyph
pub fn paint_settings_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.30;
    let stroke = Stroke::new(1.5_f32, color);

    let ys = [c.y - s * 0.72, c.y, c.y + s * 0.72];
    let knobs = [c.x - s * 0.35, c.x + s * 0.40, c.x - s * 0.10];

    for (y, kx) in ys.into_iter().zip(knobs.into_iter()) {
        painter.line_segment([Pos2::new(c.x - s, y), Pos2::new(c.x + s, y)], stroke);
        painter.circle_filled(Pos2::new(kx, y), 2.3, color);
    }
}

/// Pushpin glyph (filled / angled when pinned)
pub fn paint_pin_icon(painter: &Painter, rect: Rect, pinned: bool, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.30;
    let stroke = Stroke::new(1.6_f32, color);

    if pinned {
        // Vertical upright locked pin
        painter.line_segment(
            [Pos2::new(c.x - s * 0.55, c.y - s * 0.95), Pos2::new(c.x + s * 0.55, c.y - s * 0.95)],
            stroke,
        );
        let body = Rect::from_min_max(
            Pos2::new(c.x - s * 0.38, c.y - s * 0.9),
            Pos2::new(c.x + s * 0.38, c.y + s * 0.05),
        );
        painter.rect_filled(body, 1.5, color);
        painter.line_segment(
            [Pos2::new(c.x - s * 0.82, c.y + s * 0.12), Pos2::new(c.x + s * 0.82, c.y + s * 0.12)],
            Stroke::new(1.8_f32, color),
        );
        painter.line_segment(
            [Pos2::new(c.x, c.y + s * 0.12), Pos2::new(c.x, c.y + s * 1.05)],
            stroke,
        );
    } else {
        // Tilted unpinned pushpin
        painter.line_segment(
            [Pos2::new(c.x + s * 0.1, c.y - s * 0.95), Pos2::new(c.x + s * 0.95, c.y - s * 0.1)],
            stroke,
        );
        painter.line_segment(
            [Pos2::new(c.x + s * 0.5, c.y - s * 0.5), Pos2::new(c.x - s * 0.15, c.y + s * 0.15)],
            stroke,
        );
        painter.line_segment(
            [Pos2::new(c.x - s * 0.65, c.y - s * 0.35), Pos2::new(c.x + s * 0.35, c.y + s * 0.65)],
            stroke,
        );
        painter.line_segment(
            [Pos2::new(c.x - s * 0.25, c.y + s * 0.25), Pos2::new(c.x - s * 0.95, c.y + s * 0.95)],
            stroke,
        );
    }
}

/// Minimize horizontal bar glyph
pub fn paint_minimize_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.28;
    painter.line_segment(
        [Pos2::new(c.x - s, c.y + 1.0), Pos2::new(c.x + s, c.y + 1.0)],
        Stroke::new(1.8_f32, color),
    );
}

/// Close X glyph
pub fn paint_close_icon(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.25;
    let stroke = Stroke::new(1.75_f32, color);
    painter.line_segment([Pos2::new(c.x - s, c.y - s), Pos2::new(c.x + s, c.y + s)], stroke);
    painter.line_segment([Pos2::new(c.x + s, c.y - s), Pos2::new(c.x - s, c.y + s)], stroke);
}
