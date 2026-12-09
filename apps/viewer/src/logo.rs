//! The app's mark: an aircraft seen from above, its four rotors around a star-shaped body. Drawn
//! as vectors on a 100-unit grid, the same as `assets/brand/logo.svg`, so it stays sharp at any
//! size. The app's icon is the mark on a dark tile, as `assets/brand/icon.svg`.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};

/// The body's center, and the rotors' centers around it
const BODY: (f32, f32) = (50.0, 50.0);
const ROTORS: [(f32, f32); 4] = [(26.0, 26.0), (74.0, 26.0), (26.0, 74.0), (74.0, 74.0)];
const ROTOR_RADIUS: f32 = 13.0;

/// The colors of the app's icon, as `assets/brand/icon.svg`
pub const ICON_FILL: Color32 = Color32::from_rgb(0x0f, 0x11, 0x15);
pub const ICON_INK: Color32 = Color32::from_rgb(0xec, 0xee, 0xf1);

/// The icon's tile on the grid: the mark's 100 units and a margin of 14 around, rounded by 28
#[cfg(not(target_arch = "wasm32"))]
const TILE: (f32, f32) = (-14.0, 114.0);
#[cfg(not(target_arch = "wasm32"))]
const TILE_RADIUS: f32 = 28.0;
const ROTOR_STROKE: f32 = 4.5;
const ROTOR_GAP_DEGREES: f32 = 50.0;

/// Paints the mark in the square `rect`, the aircraft in `ink`
pub fn paint(painter: &Painter, rect: Rect, ink: Color32) {
    let scale = rect.width() / 100.0;
    let p = |(x, y): (f32, f32)| rect.min + egui::vec2(x, y) * scale;
    let body = p(BODY);

    // The rotors: rings open towards the body, where the arms come in
    for &rotor in &ROTORS {
        let center = p(rotor);
        let toward = (body - center).angle();
        let gap = ROTOR_GAP_DEGREES.to_radians();
        let points: Vec<Pos2> = (0..=32)
            .map(|i| {
                let a = toward + gap + (std::f32::consts::TAU - 2.0 * gap) * i as f32 / 32.0;
                center + egui::Vec2::angled(a) * ROTOR_RADIUS * scale
            })
            .collect();
        painter.add(Shape::line(points, Stroke::new(ROTOR_STROKE * scale, ink)));
    }
    // The body: a star of four points toward the rotors, its sides curved in
    let outline = body_outline(body, ROTORS.map(p), scale);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(body, ink);
    for &point in &outline {
        mesh.colored_vertex(point, ink);
    }
    let count = outline.len() as u32;
    for i in 0..count {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % count);
    }
    painter.add(mesh);
    // A thin line of the same ink smooths the mesh's edge
    painter.add(Shape::closed_line(outline, Stroke::new(1.0, ink)));
}

/// The body's outline around `center`: a point toward each rotor, and between two points a side
/// curved in toward the center
fn body_outline(center: Pos2, rotors: [Pos2; 4], scale: f32) -> Vec<Pos2> {
    // Clockwise on the screen: top left, top right, bottom right, bottom left
    let order = [rotors[0], rotors[1], rotors[3], rotors[2]];
    let tips = order.map(|rotor| center + (rotor - center) * 0.7);
    let mut outline = Vec::new();
    for i in 0..4 {
        let (from, to) = (tips[i], tips[(i + 1) % 4]);
        let middle = from + (to - from) * 0.5;
        // The side bends in, toward the center
        let control = center + (middle - center) * 0.3;
        let curve = egui::epaint::QuadraticBezierShape::from_points_stroke(
            [from, control, to],
            false,
            Color32::TRANSPARENT,
            Stroke::NONE,
        );
        let points = curve.flatten(Some(0.05 * scale.max(0.2)));
        outline.extend(points.into_iter().skip(usize::from(i > 0)));
    }
    // The last side ends where the first starts
    outline.pop();
    outline
}

/// The app's icon as straight RGBA pixels, `size` on a side, for the window and the Dock: the tile
/// inset in the square as macOS app icons are (824 of 1024), the corners transparent. Drawn with
/// 4 × 4 samples a pixel, from the geometry of the mark.
#[cfg(not(target_arch = "wasm32"))]
pub fn icon_rgba(size: u32) -> Vec<u8> {
    const SAMPLES: u32 = 4;
    // The square spans the tile and its inset, centered on the mark
    let span = (TILE.1 - TILE.0) * 1024.0 / 824.0;
    let origin = BODY.0 - span / 2.0;
    let unit = span / size as f32;
    let body = Pos2::from(BODY);
    let outline = body_outline(body, ROTORS.map(Pos2::from), 1.0);
    let star = egui::Rect::from_points(&outline);
    let gap = ROTOR_GAP_DEGREES.to_radians();

    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut tile, mut ink) = (0u32, 0u32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let point = Pos2::new(
                        origin + (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) * unit,
                        origin + (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) * unit,
                    );
                    if !in_tile(point) {
                        continue;
                    }
                    tile += 1;
                    let on_rotor = ROTORS.iter().any(|&rotor| {
                        let center = Pos2::from(rotor);
                        let offset = point - center;
                        let toward = (body - center).angle();
                        let off_gap = angle_between(offset.angle(), toward) > gap;
                        (offset.length() - ROTOR_RADIUS).abs() <= ROTOR_STROKE / 2.0 && off_gap
                    });
                    if on_rotor || (star.contains(point) && inside(&outline, point)) {
                        ink += 1;
                    }
                }
            }
            let covered = tile.max(1) as f32;
            let mix = |fill: u8, ink_channel: u8| {
                let fill_part = f32::from(fill) * (tile - ink) as f32;
                let ink_part = f32::from(ink_channel) * ink as f32;
                ((fill_part + ink_part) / covered).round() as u8
            };
            rgba.extend([
                mix(ICON_FILL.r(), ICON_INK.r()),
                mix(ICON_FILL.g(), ICON_INK.g()),
                mix(ICON_FILL.b(), ICON_INK.b()),
                (255 * tile / (SAMPLES * SAMPLES)) as u8,
            ]);
        }
    }
    rgba
}

/// Inside the rounded tile
#[cfg(not(target_arch = "wasm32"))]
fn in_tile(point: Pos2) -> bool {
    let (low, high) = (TILE.0 + TILE_RADIUS, TILE.1 - TILE_RADIUS);
    let nearest = Pos2::new(point.x.clamp(low, high), point.y.clamp(low, high));
    let inside_square =
        (TILE.0..=TILE.1).contains(&point.x) && (TILE.0..=TILE.1).contains(&point.y);
    inside_square && point.distance(nearest) <= TILE_RADIUS
}

/// The angle from `a` to `b`, from 0 to π
#[cfg(not(target_arch = "wasm32"))]
fn angle_between(a: f32, b: f32) -> f32 {
    let turn = std::f32::consts::TAU;
    let d = (a - b).rem_euclid(turn);
    d.min(turn - d)
}

/// Inside the closed `polygon`, by the even-odd rule
#[cfg(not(target_arch = "wasm32"))]
fn inside(polygon: &[Pos2], point: Pos2) -> bool {
    let mut odd = false;
    let mut previous = polygon[polygon.len() - 1];
    for &current in polygon {
        if (current.y > point.y) != (previous.y > point.y) {
            let x = previous.x
                + (point.y - previous.y) / (current.y - previous.y) * (current.x - previous.x);
            if point.x < x {
                odd = !odd;
            }
        }
        previous = current;
    }
    odd
}

// The icon is drawn natively only
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// The icon of the app's bundle, `assets/brand/icon@2x.png`, from which the packager makes the
    /// Finder's: 512 points at twice the pixels, written from the mark with `VIEWER_WRITE_ICON=1`
    /// after a change to it
    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test writes and reads the bundle's icon"
    )]
    fn the_bundles_icon_is_drawn_from_the_mark() {
        const SIZE: u32 = 1024;
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/brand/icon@2x.png");
        if std::env::var_os("VIEWER_WRITE_ICON").is_some() {
            let file = std::fs::File::create(&path).unwrap();
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), SIZE, SIZE);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&icon_rgba(SIZE)).unwrap();
        }
        let decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        let reader = decoder.read_info().unwrap();
        assert_eq!((reader.info().width, reader.info().height), (SIZE, SIZE));
    }

    #[test]
    fn the_icon_is_the_mark_on_a_tile_with_transparent_corners() {
        let size = 64;
        let rgba = icon_rgba(size);
        assert_eq!(rgba.len(), (size * size * 4) as usize);
        let pixel = |x: u32, y: u32| {
            let i = ((y * size + x) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };
        // A corner, outside the tile
        assert_eq!(pixel(0, 0)[3], 0);
        // The body, at the center
        assert_eq!(pixel(size / 2, size / 2), [0xec, 0xee, 0xf1, 255]);
        // The tile, between the body and a rotor's ring
        assert_eq!(pixel(size / 2, size * 3 / 10), [0x0f, 0x11, 0x15, 255]);
    }
}
