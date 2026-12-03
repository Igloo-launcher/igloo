//! The Igloo mark: the penguin head in profile, traced from the artwork and drawn as
//! plain polygons so it stays crisp from 16 px up to a full-screen header.
//!
//! Three shapes make the whole drawing: the body silhouette (head, beak, neck and the
//! slash where it is cut off), the slit of the open beak, and the eye. The face is the
//! page behind the body, not a painted shape, which is why the mark keeps its opening
//! even when it is drawn on a panel colour.

use eframe::egui::{self, Color32, Pos2, Rect};

/// Design grid the traced points live on. The drawing touches all four edges.
const DESIGN_W: f32 = 512.0;
const DESIGN_H: f32 = 357.0;

/// Body: crown, brow, beak, the notch under the beak, throat and the cut neck.
const BODY: &[(f32, f32)] = &[
    (267.8, 0.0),
    (295.1, 0.0),
    (328.5, 6.2),
    (367.0, 22.3),
    (390.5, 39.7),
    (407.9, 59.5),
    (421.5, 83.1),
    (441.3, 137.6),
    (471.1, 152.5),
    (494.6, 172.3),
    (508.3, 195.9),
    (512.0, 210.8),
    (452.5, 212.0),
    (415.3, 209.5),
    (396.7, 218.2),
    (378.1, 239.3),
    (370.7, 254.1),
    (367.0, 267.8),
    (368.2, 291.3),
    (380.6, 324.8),
    (365.7, 303.7),
    (350.8, 288.9),
    (328.5, 274.0),
    (343.4, 269.0),
    (357.0, 256.6),
    (378.1, 219.4),
    (369.4, 204.6),
    (353.3, 188.4),
    (343.4, 182.2),
    (316.1, 173.6),
    (340.9, 159.9),
    (355.8, 146.3),
    (360.8, 133.9),
    (358.3, 114.1),
    (352.1, 102.9),
    (340.9, 91.7),
    (329.8, 85.5),
    (317.4, 81.8),
    (290.1, 83.1),
    (270.3, 91.7),
    (249.2, 109.1),
    (238.0, 124.0),
    (230.6, 138.8),
    (225.6, 158.7),
    (225.6, 187.2),
    (230.6, 205.8),
    (235.5, 215.7),
    (257.9, 240.5),
    (286.4, 259.1),
    (245.5, 259.1),
    (223.1, 265.3),
    (202.1, 275.2),
    (186.0, 286.4),
    (163.6, 308.7),
    (152.5, 324.8),
    (138.8, 357.0),
    (0.0, 357.0),
    (7.4, 338.4),
    (27.3, 302.5),
    (50.8, 267.8),
    (74.4, 238.0),
    (79.3, 228.1),
    (90.5, 176.0),
    (101.7, 141.3),
    (119.0, 102.9),
    (133.9, 79.3),
    (161.2, 48.3),
    (194.6, 23.6),
    (234.3, 6.2),
];

/// The white sliver of the open beak. Painted in the page colour, so it is a cut.
const MOUTH: &[(f32, f32)] = &[
    (445.06, 152.48),
    (457.45, 157.44),
    (479.77, 172.32),
    (492.16, 187.2),
    (498.36, 202.07),
    (473.57, 192.15),
    (432.66, 181.0),
    (378.11, 172.32),
    (422.74, 171.08),
    (453.73, 174.8),
    (454.97, 172.32),
];

const EYE_C: (f32, f32) = (316.21, 128.72);
const EYE_R: f32 = 16.41;

/// Maps the design grid onto `rect`, keeping the aspect and centring the drawing.
fn fit(rect: Rect, fill: f32) -> impl Fn(f32, f32) -> Pos2 {
    let scale = rect.width().min(rect.height()) * fill / DESIGN_W.max(DESIGN_H);
    let centre = rect.center();
    move |x, y| {
        Pos2::new(
            centre.x + (x - DESIGN_W * 0.5) * scale,
            centre.y + (y - DESIGN_H * 0.5) * scale,
        )
    }
}

/// The reference artwork is a dark penguin on a light field, and the tile keeps that
/// polarity so the icon looks like the drawing it came from.
const TILE: u8 = 245;
const MARK: u8 = 16;

/// Point in polygon by ray casting, which handles the concave outline.
fn in_polygon(pts: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut inside = false;
    let n = pts.len();
    for i in 0..n {
        let (x1, y1) = pts[i];
        let (x2, y2) = pts[(i + 1) % n];
        if (y1 > y) != (y2 > y) {
            let t = (y - y1) / (y2 - y1);
            if x < x1 + t * (x2 - x1) {
                inside = !inside;
            }
        }
    }
    inside
}

/// Rasterises the bare mark in `ink` on transparent. No longer drawn by the app (the bar
/// uses the tile icon, whose face pocket holds up at small sizes), but kept as the
/// reference render for the tests and the `dump_icons` inspection dumps.
#[allow(dead_code)]
pub fn mark_rgba(size: u32, ink: Color32) -> Vec<u8> {
    let s = size as f32;
    let place = fit(Rect::from_min_size(Pos2::ZERO, egui::vec2(s, s)), 0.98);
    let body: Vec<(f32, f32)> = BODY.iter().map(|&(x, y)| { let p = place(x, y); (p.x, p.y) }).collect();
    let mouth: Vec<(f32, f32)> = MOUTH.iter().map(|&(x, y)| { let p = place(x, y); (p.x, p.y) }).collect();
    let eye = place(EYE_C.0, EYE_C.1);
    let eye_r = EYE_R * 0.98 * s / DESIGN_W.max(DESIGN_H);

    const N: u32 = 4;
    let n = (N * N) as f32;
    let (r, g, b) = (ink.r(), ink.g(), ink.b());
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut cover = 0.0f32;
            for sy in 0..N {
                for sx in 0..N {
                    let x = px as f32 + (sx as f32 + 0.5) / N as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / N as f32;
                    let on = in_polygon(&body, x, y) && !in_polygon(&mouth, x, y)
                        || (x - eye.x).powi(2) + (y - eye.y).powi(2) < eye_r * eye_r;
                    if on {
                        cover += 1.0;
                    }
                }
            }
            out.extend_from_slice(&[r, g, b, (cover / n * 255.0) as u8]);
        }
    }
    out
}

/// Rasterises a `size x size` RGBA icon: a pale rounded tile with the dark penguin.
pub fn icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    let radius = s * 0.22;
    let place = fit(Rect::from_min_size(Pos2::ZERO, egui::vec2(s, s)), 0.86);
    let body: Vec<(f32, f32)> = BODY
        .iter()
        .map(|&(x, y)| {
            let p = place(x, y);
            (p.x, p.y)
        })
        .collect();
    let mouth: Vec<(f32, f32)> = MOUTH
        .iter()
        .map(|&(x, y)| {
            let p = place(x, y);
            (p.x, p.y)
        })
        .collect();
    let scale = 0.86 * s / DESIGN_W.max(DESIGN_H);
    let eye = place(EYE_C.0, EYE_C.1);
    let eye_r = EYE_R * scale;

    // 3x3 supersampling keeps the curves smooth at 32 px and below.
    const N: u32 = 3;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut tile, mut mark) = (0.0f32, 0.0f32);
            for sy in 0..N {
                for sx in 0..N {
                    let x = px as f32 + (sx as f32 + 0.5) / N as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / N as f32;
                    if !in_rounded_square(x, y, s, radius) {
                        continue;
                    }
                    tile += 1.0;
                    let ink = in_polygon(&body, x, y) && !in_polygon(&mouth, x, y)
                        || (x - eye.x).powi(2) + (y - eye.y).powi(2) < eye_r * eye_r;
                    if ink {
                        mark += 1.0;
                    }
                }
            }
            let n = (N * N) as f32;
            let (tile, mark) = (tile / n, mark / n);
            let v = TILE as f32 * (tile - mark).max(0.0) + MARK as f32 * mark;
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

    /// A point well inside the beak slit, found by walking the design grid so the
    /// sliver's concavity cannot put the sample outside it.
    fn inside_mouth() -> (f32, f32) {
        let mut y = 130.0;
        while y < 240.0 {
            let mut x = 340.0;
            while x < 510.0 {
                let core = [(0.0, 0.0), (6.0, 0.0), (-6.0, 0.0), (0.0, 6.0), (0.0, -6.0)]
                    .iter()
                    .all(|&(dx, dy)| in_polygon(MOUTH, x + dx, y + dy));
                if core {
                    return (x, y);
                }
                x += 1.0;
            }
            y += 1.0;
        }
        panic!("no point inside the beak slit");
    }

    #[test]
    fn mark_is_transparent_outside_the_body() {
        let size = 128u32;
        let ink = Color32::from_rgb(200, 210, 220);
        let px = mark_rgba(size, ink);
        assert_eq!(px.len() as u32, size * size * 4);
        // A corner of the square is outside the drawing, so nothing is painted there.
        assert_eq!(px[3], 0, "the corner stays clear");
        let solid = px.chunks(4).find(|c| c[3] > 250).expect("the body is painted");
        assert_eq!((solid[0], solid[1], solid[2]), (200, 210, 220));
        let lit = px.chunks(4).filter(|c| c[3] > 128).count();
        let pct = lit * 100 / (size * size) as usize;
        assert!((20..45).contains(&pct), "the mark covers {pct}% of the square");
    }

    #[test]
    fn icon_has_a_light_tile_and_a_dark_mark() {
        let size = 64;
        let px = icon_rgba(size);
        assert_eq!(px.len() as u32, size * size * 4);
        assert!(
            px.chunks(4).filter(|c| c[0] < 60).count() * 100 / (size * size) as usize >= 12,
            "the penguin is the main shape"
        );
        assert!(px.chunks(4).any(|c| c[0] > 200), "the tile is light");
        // Corners are outside the rounded tile.
        assert_eq!(px[3], 0, "a rounded corner is transparent");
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
    fn beak_slit_cuts_into_the_body() {
        let size = 256u32;
        let px = icon_rgba(size);
        let place = fit(Rect::from_min_size(Pos2::ZERO, egui::vec2(256.0, 256.0)), 0.86);
        let (x, y) = inside_mouth();
        let p = place(x, y);
        let at = |x: u32, y: u32| px[((y * size + x) * 4) as usize];
        assert!(at(p.x as u32, p.y as u32) > 150, "the slit is a cut, not ink");
    }

    #[test]
    fn the_drawn_mark_stops_at_its_bounds() {
        // Nothing may be painted outside the design grid, or the texture would clip the beak.
        let place = fit(Rect::from_min_size(Pos2::ZERO, egui::vec2(256.0, 256.0)), 0.98);
        for &(x, y) in BODY.iter().chain(MOUTH.iter()) {
            let p = place(x, y);
            assert!(p.x >= -0.5 && p.x <= 256.5 && p.y >= -0.5 && p.y <= 256.5);
        }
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
