//! The Igloo mark: the app icon, a solid igloo standing on its snow base with a play
//! triangle cut clean through as the doorway. One bold shape, so it still reads at
//! 16 px, and the doorway says "launch a game" without adding a mascot or a second
//! drawing to the tile. It is drawn as a vector silhouette (dome, base, one triangle)
//! in VectorCraft (`vectorcraft-cli run` drives it headless: two paths united, the
//! triangle subtracted with pathfinder, then a PNG export) and rendered once at
//! 1024 px, so the outline stays crisp at every size.
//!
//! The drawing ships as one high resolution monochrome mask
//! (`assets/icons/igloo-mark.png`, white ink on transparent, 730x380) rather than a
//! bag of polygons: it is the artwork the project actually uses, and every size the
//! app needs - the 16 px menu icon up to the 256 px installed icon and the bar-sized
//! texture - is resampled from that master with an area filter, so no size is a
//! blurry upscale of a smaller bitmap. The tile keeps the polarity of the drawing:
//! pale field, dark ink.

use eframe::egui::Color32;
use std::sync::OnceLock;

/// White ink on transparent, trimmed to the drawing.
const INK_PNG: &[u8] = include_bytes!("../assets/icons/igloo-mark.png");

const SRC_W: u32 = 730;
const SRC_H: u32 = 380;

/// How much of the square the mark spans on the tile. The drawing is wide and low, so
/// it can run close to the tile edges without looking cramped.
const ICON_FILL: f32 = 0.94;

/// The tile is the light field the mark is drawn on, so the icon reads like the
/// drawing it came from.
const TILE: u8 = 245;
const MARK: u8 = 16;

/// The embedded mask's alpha channel, decoded once.
fn ink() -> &'static [u8] {
    static CACHE: OnceLock<Vec<u8>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let image = crate::png::decode(INK_PNG).expect("assets/icons/igloo-mark.png decodes");
        image.rgba.chunks_exact(4).map(|px| px[3]).collect()
    })
}

/// Where the mark sits inside a `size` x `size` square: centred, keeping the
/// drawing's aspect, no wider or taller than `fill` of the square.
struct Placement {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

fn placement(size: f32, fill: f32) -> Placement {
    let bounds = size * fill;
    let aspect = SRC_W as f32 / SRC_H as f32;
    let width = if aspect >= 1.0 { bounds } else { bounds * aspect };
    let height = width / aspect;
    Placement {
        left: (size - width) * 0.5,
        top: (size - height) * 0.5,
        width,
        height,
    }
}

/// Ink coverage of one output pixel, averaged over every source pixel it covers.
fn coverage(place: &Placement, px: u32, py: u32) -> f32 {
    let x0 = ((px as f32 - place.left) / place.width).clamp(0.0, 1.0);
    let x1 = ((px as f32 + 1.0 - place.left) / place.width).clamp(0.0, 1.0);
    let y0 = ((py as f32 - place.top) / place.height).clamp(0.0, 1.0);
    let y1 = ((py as f32 + 1.0 - place.top) / place.height).clamp(0.0, 1.0);
    let area = (x1 - x0) * (y1 - y0);
    if area <= 0.0 {
        return 0.0;
    }

    let source = ink();
    let (sx0, sx1) = (x0 * SRC_W as f32, x1 * SRC_W as f32);
    let (sy0, sy1) = (y0 * SRC_H as f32, y1 * SRC_H as f32);
    let mut lit = 0.0;
    let mut y = sy0.floor() as u32;
    let end_y = sy1.ceil() as u32;
    while y < end_y {
        let wy = (sy1.min(y as f32 + 1.0) - sy0.max(y as f32)).max(0.0);
        let mut x = sx0.floor() as u32;
        let end_x = sx1.ceil() as u32;
        while x < end_x {
            let wx = (sx1.min(x as f32 + 1.0) - sx0.max(x as f32)).max(0.0);
            if x < SRC_W && y < SRC_H {
                lit += wx * wy * source[(y * SRC_W + x) as usize] as f32 / 255.0;
            }
            x += 1;
        }
        y += 1;
    }
    (lit / (SRC_W as f32 * SRC_H as f32 * area)).clamp(0.0, 1.0)
}

/// Rasterises the bare mark in `ink` on transparent. Not drawn by the app (the bar
/// uses the tile icon), but kept as the reference render for the tests and the
/// `dump_icons` inspection dumps.
#[allow(dead_code)]
pub fn mark_rgba(size: u32, ink_colour: Color32) -> Vec<u8> {
    let place = placement(size as f32, 0.98);
    let (r, g, b) = (ink_colour.r(), ink_colour.g(), ink_colour.b());
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let cover = coverage(&place, px, py);
            out.extend_from_slice(&[r, g, b, (cover * 255.0).round() as u8]);
        }
    }
    out
}

/// Rasterises a `size` x `size` RGBA icon: a pale rounded tile with the dark mark.
pub fn icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    let radius = s * 0.22;
    let place = placement(s, ICON_FILL);

    // 3x3 supersampling keeps the rounded corners smooth at 32 px and below.
    const N: u32 = 3;
    let n = (N * N) as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut tile = 0.0f32;
            for sy in 0..N {
                for sx in 0..N {
                    let x = px as f32 + (sx as f32 + 0.5) / N as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / N as f32;
                    if in_rounded_square(x, y, s, radius) {
                        tile += 1.0;
                    }
                }
            }
            let tile = tile / n;
            let mark = coverage(&place, px, py);
            let v = TILE as f32 * (1.0 - mark) + MARK as f32 * mark;
            out.extend_from_slice(&[v as u8, v as u8, v as u8, (tile * 255.0) as u8]);
        }
    }
    out
}

fn in_rounded_square(x: f32, y: f32, size: f32, radius: f32) -> bool {
    let half = size * 0.5;
    let qx = (x - half).abs() - (half - radius);
    let qy = (y - half).abs() - (half - radius);
    let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0);
    outside <= radius
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel of an icon at a point given in master-drawing coordinates
    /// (0..1 across the igloo's width and height).
    fn at_mark(px: &[u8], size: u32, fx: f32, fy: f32) -> u8 {
        let place = placement(size as f32, ICON_FILL);
        let x = (place.left + fx * place.width) as u32;
        let y = (place.top + fy * place.height) as u32;
        px[((y * size + x) * 4) as usize]
    }

    #[test]
    fn mark_is_transparent_outside_the_igloo() {
        let size = 128u32;
        let ink_colour = Color32::from_rgb(200, 210, 220);
        let px = mark_rgba(size, ink_colour);
        assert_eq!(px.len() as u32, size * size * 4);
        // A corner of the square is outside the drawing, so nothing is painted there.
        assert_eq!(px[3], 0, "the corner stays clear");
        let solid = px.chunks(4).find(|c| c[3] > 250).expect("the dome is painted");
        assert_eq!((solid[0], solid[1], solid[2]), (200, 210, 220));
        let lit = px.chunks(4).filter(|c| c[3] > 128).count();
        let pct = lit * 100 / (size * size) as usize;
        assert!((26..42).contains(&pct), "the mark covers {pct}% of the square");
    }

    #[test]
    fn icon_has_a_light_tile_and_a_dark_mark() {
        let size = 64;
        let px = icon_rgba(size);
        assert_eq!(px.len() as u32, size * size * 4);
        let dark = px.chunks(4).filter(|c| c[0] < 60).count() * 100 / (size * size) as usize;
        assert!(dark >= 10, "the igloo lines and door are the main shape, got {dark}%");
        assert!(px.chunks(4).any(|c| c[0] > 200), "the tile is light");
        // Corners are outside the rounded tile.
        assert_eq!(px[3], 0, "a rounded corner is transparent");
    }

    #[test]
    fn play_door_is_cut_out_of_the_igloo() {
        let size = 256u32;
        let px = icon_rgba(size);
        // The triangle is a hole through the dome: its centre shows the pale tile,
        // while the dome above, the wall beside it and the base under it stay ink.
        assert!(at_mark(&px, size, 0.50, 0.62) > 200, "the play triangle is a cut-out");
        assert!(at_mark(&px, size, 0.50, 0.15) < 80, "the dome above it is ink");
        assert!(at_mark(&px, size, 0.25, 0.30) < 80, "the dome beside it is ink");
        assert!(at_mark(&px, size, 0.06, 0.90) < 80, "the snow base is ink");
        assert!(at_mark(&px, size, 0.50, 0.97) < 80, "the base under the door is ink");
    }

    #[test]
    fn mark_is_centred_in_the_tile() {
        let size = 128u32;
        let px = icon_rgba(size);
        let (mut left, mut right, mut top, mut bottom) = (size, 0, size, 0);
        for y in 0..size {
            for x in 0..size {
                if px[((y * size + x) * 4) as usize] < 100 {
                    left = left.min(x);
                    right = right.max(x);
                    top = top.min(y);
                    bottom = bottom.max(y);
                }
            }
        }
        let cx = (left + right) / 2;
        let cy = (top + bottom) / 2;
        assert!(
            (cx as i32 - size as i32 / 2).abs() <= size as i32 / 12,
            "mark centre x {cx} should sit near {}",
            size / 2
        );
        assert!(
            (cy as i32 - size as i32 / 2).abs() <= size as i32 / 12,
            "mark centre y {cy} should sit near {}",
            size / 2
        );
    }

    #[test]
    #[ignore]
    fn dump_icons() {
        for size in [16u32, 24, 32, 48, 64, 128, 256] {
            let px = icon_rgba(size);
            let path = std::env::temp_dir().join(format!("igloo-icon-{size}.png"));
            crate::app::write_png(&path, size, size, &px).unwrap();
        }
        for size in [24u32, 26, 96] {
            let px = mark_rgba(size, Color32::from_gray(230));
            let path = std::env::temp_dir().join(format!("igloo-mark-{size}.png"));
            crate::app::write_png(&path, size, size, &px).unwrap();
        }
    }
}

