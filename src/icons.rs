//! Phosphor Icons (Bold, MIT, assets/fonts/Phosphor-LICENSE.txt) plus a hand-drawn Tux.
#![allow(dead_code)]

use eframe::egui;

pub const PLAY: &str = "\u{e3d0}";
pub const DOWNLOAD: &str = "\u{e20c}";
pub const STOP: &str = "\u{e46c}";
pub const REFRESH: &str = "\u{e094}";
pub const MORE: &str = "\u{e1fe}";
pub const WRENCH: &str = "\u{e5d4}";
pub const FIRE: &str = "\u{e242}";
pub const UNDO: &str = "\u{e038}";
pub const FOLDER: &str = "\u{e256}";
pub const TRASH: &str = "\u{e4a6}";
pub const PLUS: &str = "\u{e3d4}";
pub const SEARCH: &str = "\u{e30c}";
pub const FILTER: &str = "\u{e266}";
pub const COPY: &str = "\u{e1ca}";
pub const CHECK: &str = "\u{e182}";
pub const CHECK_CIRCLE: &str = "\u{e184}";
pub const EXPORT: &str = "\u{eaf0}";
pub const DESKTOP: &str = "\u{e560}";
pub const USER_CIRCLE: &str = "\u{e4c4}";
pub const GEAR: &str = "\u{e270}";
pub const LIBRARY: &str = "\u{e758}";
pub const PULSE: &str = "\u{e000}";
pub const NOTE: &str = "\u{e348}";
pub const SLIDERS: &str = "\u{e432}";
pub const ROCKET: &str = "\u{e3fe}";
pub const INFO: &str = "\u{e2ce}";
pub const DISK: &str = "\u{e2a0}";
pub const CONTROLLER: &str = "\u{e26e}";
pub const EXTERNAL: &str = "\u{e5de}";
pub const MINUS: &str = "\u{e32a}";
pub const WARNING: &str = "\u{e4e0}";
pub const STACK: &str = "\u{e466}";
pub const DOT: &str = "\u{ecde}";
pub const X: &str = "\u{e4f6}";
pub const CLOCK: &str = "\u{e19a}";
pub const PIN: &str = "\u{e3e2}";
pub const PIN_OFF: &str = "\u{e3e4}";
pub const GLOBE: &str = "\u{e288}";
/// The font's actual glyphs: e4ea is full-signal wifi, e4f2 is wifi with a slash.
pub const WIFI_HIGH: &str = "\u{e4ea}";
pub const WIFI_SLASH: &str = "\u{e4f2}";
pub const SHIELD_CHECK: &str = "\u{e40c}";
pub const LIGHTNING: &str = "\u{e2de}";
pub const STOREFRONT: &str = "\u{e470}";
pub const GRID_FOUR: &str = "\u{e296}";
pub const SORT: &str = "\u{e098}";
pub const SORT_ASC: &str = "\u{e444}";
pub const SORT_DESC: &str = "\u{e446}";

/// A per-store icon so filter menus and info rows do not all reuse the stack mark.
pub fn store_icon(source: &str) -> &'static str {
    if source.eq_ignore_ascii_case("Steam") {
        CONTROLLER
    } else if source.eq_ignore_ascii_case("Epic") || source.eq_ignore_ascii_case("Epic Games") {
        ROCKET
    } else if source.eq_ignore_ascii_case("Heroic") {
        SHIELD_CHECK
    } else if source.eq_ignore_ascii_case("Lutris") {
        CONTROLLER
    } else if source.eq_ignore_ascii_case("Faugus") {
        PLAY
    } else if source.eq_ignore_ascii_case("Manual") {
        FOLDER
    } else {
        STACK
    }
}

pub fn with(icon: &str, label: &str) -> String {
    format!("{icon}  {label}")
}

/// The penguin mark for a game that runs natively on Linux. Phosphor has no Tux glyph, so it is
/// drawn from a body, a face and two feet. Everything derives from `rect`, so it stays centred
/// at any size; the face is cut out with `backdrop` so the mark reads at 12px as well as at 40px.
pub fn paint_tux(
    painter: &egui::Painter,
    rect: egui::Rect,
    color: egui::Color32,
    backdrop: egui::Color32,
) {
    let w = rect.width();
    let h = rect.height();
    let cx = rect.center().x;
    let top = rect.top();
    let body_w = (w * 0.92).min(h * 0.66);
    let head_r = body_w * 0.46;

    // Body: a stadium shape, with a rounder head sitting on top of it.
    let body = egui::Rect::from_min_max(
        egui::pos2(cx - body_w * 0.5, top + h * 0.26),
        egui::pos2(cx + body_w * 0.5, top + h * 0.95),
    );
    painter.rect_filled(body, egui::CornerRadius::same((body_w * 0.5) as u8), color);
    painter.circle_filled(egui::pos2(cx, top + head_r), head_r, color);

    // Face: two eyes and a beak, cut out of the silhouette so they stay visible on a dark row.
    let eye_r = (body_w * 0.085).max(0.6);
    let eye_y = top + h * 0.28;
    painter.circle_filled(egui::pos2(cx - body_w * 0.20, eye_y), eye_r, backdrop);
    painter.circle_filled(egui::pos2(cx + body_w * 0.20, eye_y), eye_r, backdrop);
    let beak_w = body_w * 0.26;
    let beak_y = eye_y + eye_r + h * 0.02;
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(cx - beak_w * 0.5, beak_y),
            egui::pos2(cx + beak_w * 0.5, beak_y),
            egui::pos2(cx, beak_y + beak_w * 0.55),
        ],
        backdrop,
        egui::Stroke::NONE,
    ));

    // Feet, peeking out below the body.
    let foot_w = (body_w * 0.40).max(2.0);
    let foot_h = (h * 0.07).max(1.0);
    for dx in [-1.0f32, 1.0] {
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(cx + dx * body_w * 0.24 - foot_w * 0.5, top + h * 0.93),
                egui::vec2(foot_w, foot_h),
            ),
            egui::CornerRadius::same(1),
            color,
        );
    }
}

/// Same penguin as [`paint_tux`], rasterised so it can also be used as an image widget (some
/// layouts paint more reliably through a texture than through a raw painter).
pub fn tux_rgba(size: u32) -> Vec<u8> {
    let mut out = vec![0u8; (size * size * 4) as usize];
    let n = size as f32;
    // A round head on a wider body, two feet, and a white belly with a small beak above it.
    // Kept as one silhouette so it still reads at 10 px next to a line of text.
    let inside = |x: f32, y: f32| -> bool {
        let head = {
            let dx = x - 0.5;
            let dy = y - 0.21;
            dx * dx + dy * dy <= 0.175 * 0.175
        };
        let body = {
            let dx = (x - 0.5f32) / 0.35f32;
            let dy = (y - 0.6f32) / 0.295f32;
            dx * dx + dy * dy <= 1.0
        };
        let feet = (y >= 0.875 && y <= 0.945)
            && ((x >= 0.18 && x <= 0.44) || (x >= 0.56 && x <= 0.82));
        head || body || feet
    };
    let belly = |x: f32, y: f32| {
        let dx = (x - 0.5) / 0.205;
        let dy = (y - 0.67) / 0.185;
        dx * dx + dy * dy <= 1.0
    };
    let eye = |x: f32, y: f32| {
        let l = (x - 0.44).powi(2) + (y - 0.21).powi(2) <= 0.026 * 0.026;
        let r = (x - 0.56).powi(2) + (y - 0.21).powi(2) <= 0.026 * 0.026;
        l || r
    };
    let beak = |x: f32, y: f32| {
        // A small triangle pointing down, clear of the belly so it still shows at 10 px.
        if y < 0.3 || y > 0.365 {
            return false;
        }
        let t = (y - 0.3) / 0.065;
        let half = 0.055 * (1.0 - t);
        (x - 0.5).abs() <= half
    };

    for py in 0..size {
        for px in 0..size {
            let mut cov = 0.0f32;
            let mut belly_cov = 0.0f32;
            for sy in 0..3 {
                for sx in 0..3 {
                    let x = (px as f32 + (sx as f32 + 0.5) / 3.0) / n;
                    let y = (py as f32 + (sy as f32 + 0.5) / 3.0) / n;
                    if inside(x, y) && !eye(x, y) && !beak(x, y) {
                        cov += 1.0 / 9.0;
                        if belly(x, y) {
                            belly_cov += 1.0 / 9.0;
                        }
                    }
                }
            }
            let i = ((py * size + px) * 4) as usize;
            out[i] = 255;
            out[i + 1] = 255;
            out[i + 2] = 255;
            // The belly is drawn at partial alpha instead of a hole, so the silhouette
            // stays continuous while the white front still reads at 10 px.
            let mut alpha = cov;
            if cov > 0.0 {
                alpha *= 1.0 - 0.55 * (belly_cov / cov);
            }
            out[i + 3] = (alpha * 255.0).round() as u8;
        }
    }
    out
}

/// The real Windows 11 mark, embedded from `assets/icons/windows11.png` (white panes, real
/// alpha). The source file faked transparency with an opaque checkerboard; that was converted
/// to a proper alpha channel before it was committed. Drawn through a texture (see
/// `crate::app::App::win_texture`) and tinted, because painting four small rects every frame
/// mushed into an unreadable glyph at row size.
pub const WIN_PNG: &[u8] = include_bytes!("../assets/icons/windows11.png");

/// The same mark pre-scaled to 96 px, so the GPU minifies 3.7:1 into a 16 px draw instead
/// of 21:1 from the 359 px master; tiny sizes stay crisp.
pub const WIN_PNG_96: &[u8] = include_bytes!("../assets/icons/windows11-96.png");

/// Decodes [`WIN_PNG`] once; white panes on transparency, square.
pub fn win_decoded() -> Result<crate::png::Image, String> {
    static DECODED: std::sync::OnceLock<Result<crate::png::Image, String>> =
        std::sync::OnceLock::new();
    DECODED
        .get_or_init(|| crate::png::decode(WIN_PNG))
        .clone()
}

/// Decodes the 96 px variant once, for [`crate::app::App::win_texture`].
pub fn win_decoded_96() -> Result<crate::png::Image, String> {
    static DECODED: std::sync::OnceLock<Result<crate::png::Image, String>> =
        std::sync::OnceLock::new();
    DECODED
        .get_or_init(|| crate::png::decode(WIN_PNG_96))
        .clone()
}

/// The real store marks, embedded as monochrome white-on-transparent PNGs in
/// `assets/icons/` (Steam piston, Epic badge, Heroic shield, Faugus penguin-pad; each
/// derived from its original vector or icon with PIL and trimmed to the ink bbox).
/// Drawn as tinted textures (`crate::app::App::brand_texture`) so every store keeps
/// its own shape and the menu stays monochrome.
pub const STEAM_PNG: &[u8] = include_bytes!("../assets/icons/steam.png");
pub const EPIC_PNG: &[u8] = include_bytes!("../assets/icons/epic.png");
pub const HEROIC_PNG: &[u8] = include_bytes!("../assets/icons/heroic.png");
pub const LUTRIS_PNG: &[u8] = include_bytes!("../assets/icons/lutris.png");
pub const FAUGUS_PNG: &[u8] = include_bytes!("../assets/icons/faugus.png");
/// The real ProtonDB orbit mark, monochrome white like the other store marks.
pub const PROTONDB_PNG: &[u8] = include_bytes!("../assets/icons/protondb.png");

/// Pre-scaled 96 px variants; [`crate::app::App::brand_texture`] draws these so the
/// GPU minifies about 6:1 into a 16 px menu row instead of 30:1 from the masters.
pub const STEAM_PNG_96: &[u8] = include_bytes!("../assets/icons/steam-96.png");
pub const EPIC_PNG_96: &[u8] = include_bytes!("../assets/icons/epic-96.png");
pub const HEROIC_PNG_96: &[u8] = include_bytes!("../assets/icons/heroic-96.png");
pub const LUTRIS_PNG_96: &[u8] = include_bytes!("../assets/icons/lutris-96.png");
pub const FAUGUS_PNG_96: &[u8] = include_bytes!("../assets/icons/faugus-96.png");

/// Decodes one of the embedded store marks once, by name ("Steam", "Epic", ...).
pub fn brand_decoded(name: &str, small: bool) -> Result<crate::png::Image, String> {
    static CACHE: std::sync::OnceLock<
        std::collections::HashMap<(&'static str, bool), Result<crate::png::Image, String>>,
    > = std::sync::OnceLock::new();
    let map = CACHE.get_or_init(|| {
        [
            ("Steam", false),
            ("Steam", true),
            ("Epic", false),
            ("Epic", true),
            ("Heroic", false),
            ("Heroic", true),
            ("Lutris", false),
            ("Lutris", true),
            ("Faugus", false),
            ("Faugus", true),
            ("ProtonDB", false),
            ("ProtonDB", true),
        ]
        .into_iter()
        .map(|(n, s)| {
            let (big, tiny): (&[u8], &[u8]) = match n {
                "Steam" => (STEAM_PNG, STEAM_PNG_96),
                "Epic" => (EPIC_PNG, EPIC_PNG_96),
                "Heroic" => (HEROIC_PNG, HEROIC_PNG_96),
                "Lutris" => (LUTRIS_PNG, LUTRIS_PNG_96),
                "ProtonDB" => (PROTONDB_PNG, PROTONDB_PNG),
                _ => (FAUGUS_PNG, FAUGUS_PNG_96),
            };
            ((n, s), crate::png::decode(if s { tiny } else { big }))
        })
        .collect()
    });
    let key = (
        if name.eq_ignore_ascii_case("Steam") {
            "Steam"
        } else if name.eq_ignore_ascii_case("Epic") || name.eq_ignore_ascii_case("Epic Games") {
            "Epic"
        } else if name.eq_ignore_ascii_case("Heroic") {
            "Heroic"
        } else if name.eq_ignore_ascii_case("Lutris") {
            "Lutris"
        } else if name.eq_ignore_ascii_case("Faugus") {
            "Faugus"
        } else if name.eq_ignore_ascii_case("ProtonDB") {
            "ProtonDB"
        } else {
            return Err(format!("no embedded mark for store {name}"));
        },
        small,
    );
    map.get(&key).cloned().unwrap_or_else(|| Err("unknown".into()))
}

#[cfg(test)]
mod tux_tests {
    #[test]
    fn tux_has_opaque_body_and_clear_belly() {
        let rgba = super::tux_rgba(24);
        let alpha_at = |x: usize, y: usize| rgba[(y * 24 + x) * 4 + 3];
        let opaque = rgba.chunks(4).filter(|p| p[3] > 200).count();
        assert!(opaque > 100, "body should cover a good part of the icon, got {opaque}");
        // The centre of the belly is cut out, so the card behind shows through.
        assert!(alpha_at(12, 15) < 160, "belly should be lighter than the body");
        assert!(alpha_at(0, 0) < 40, "corners should be transparent");
    }
}

#[cfg(test)]
mod win_tests {
    #[test]
    fn embedded_windows_mark_decodes_to_four_white_panes() {
        let img = super::win_decoded().expect("the embedded Windows PNG must decode");
        let at = |x: usize, y: usize| -> (u8, u8, u8, u8) {
            let i = (y * img.width as usize + x) * 4;
            (
                img.rgba[i],
                img.rgba[i + 1],
                img.rgba[i + 2],
                img.rgba[i + 3],
            )
        };
        let w = img.width as usize;
        let h = img.height as usize;
        // The asset is trimmed to the logo, so the corners are pane, and the cross of
        // gaps between the panes (widened so it survives a 16 px draw) is transparent.
        assert_eq!(at(0, 0), (255, 255, 255, 255), "corner pane is ink");
        assert!(at(w / 2, h / 2).3 < 40, "centre gap should be transparent");
        // Every quadrant has a solid pane at its middle.
        for (fx, fy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            let (x, y) = ((w as f32 * fx) as usize, (h as f32 * fy) as usize);
            assert_eq!(at(x, y), (255, 255, 255, 255), "pane at {x},{y} is ink");
        }
        // The horizontal gap is wide enough to survive a 16 px draw: at least 7% of width.
        let mid = h / 2;
        let gap = (0..w)
            .filter(|x| at(*x, mid).3 < 40)
            .count();
        assert!(gap * 100 >= 7 * w, "cross gap too thin: {gap}/{w}");
    }
}

#[cfg(test)]
mod brand_tests {
    /// Every embedded store mark decodes, is white-on-transparent only, and carries ink.
    #[test]
    fn store_marks_are_white_monochrome_with_ink() {
        for name in ["Steam", "Epic", "Heroic", "Lutris", "Faugus", "ProtonDB"] {
            let img = super::brand_decoded(name, false)
                .unwrap_or_else(|e| panic!("{name} must decode: {e}"));
            let mut ink = 0usize;
            let mut bad = 0usize;
            for px in img.rgba.chunks(4) {
                if px[3] > 40 {
                    ink += 1;
                    if px[0] < 200 || px[1] < 200 || px[2] < 200 {
                        bad += 1;
                    }
                }
            }
            assert!(ink * 20 >= img.rgba.len() / 4, "{name}: too little ink ({ink})");
            assert_eq!(bad, 0, "{name}: every ink pixel must be white");
            // The 96 px variant decodes too and is smaller in the long dimension.
            let small = super::brand_decoded(name, true).expect("96 px variant must decode");
            assert!(
                small.width.max(small.height) <= 100,
                "{name} small variant is {}x{}",
                small.width,
                small.height
            );
        }
        // An unknown store has no mark.
        assert!(super::brand_decoded("GOG", false).is_err());
    }
}
