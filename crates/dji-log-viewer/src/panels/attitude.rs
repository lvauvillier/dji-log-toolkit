//! The attitude of the aircraft at the playhead, drawn in 3D with the painter: seen from behind
//! and above, so that its pitch and roll always show, over a compass ring that turns with its
//! heading and marks where the home lies, and the camera of the gimbal as a pinhole. The panel
//! shows it large with its values; the map, small on a plate.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use egui::{
    vec2, Align2, Color32, CornerRadius, Painter, Pos2, Rect, Rgba, Sense, Shape, Stroke, Ui,
};

use flight_model::{Angle, Channel, Direction, FlightLog};
use flight_scene::math::{self, Mat4};
use flight_scene::models::{self, aircraft_mesh, camera_mesh};
use flight_scene::AircraftColors;
use flight_scene::{Mesh, SolidVertex};

use crate::theme;
use crate::ui::hint::{self, Hint, Outline, Side};

/// What is drawn, in degrees: pitch up and roll right positive, headings clockwise from north
#[derive(Debug, Clone, Copy, Default)]
struct Attitude {
    pub pitch: f64,
    pub roll: f64,
    pub yaw: f64,
    /// Pitch and heading of the gimbal, when the log has them
    pub gimbal: Option<(f64, f64)>,
    /// Where the home lies from the aircraft, a bearing, when the log has both positions
    pub home: Option<f64>,
}

/// How far above the aircraft the camera looks from, in radians: high enough that a nose down
/// at full speed still shows the top of the frame
const ELEVATION: f32 = 0.9;
const RING: f32 = 1.3;
/// Room kept under the drawing for its values, on two rows at most
/// The narrowest drawing, when the panel is low
const MIN_WIDTH: f32 = 60.0;
/// Room between two rows of values
const ROW_GAP: f32 = 4.0;
/// Room between the drawing and its values
const VALUES_GAP: f32 = 8.0;
/// The height of the drawing for its width
const HEIGHT: f32 = 0.76;
/// How far the picture of the camera is drawn from its lens
const DEPTH: f32 = 0.85;
/// The ring lies under the aircraft
const GROUND: f32 = -0.45;
/// The colors of the front arms, as the lights of a drone's front: the 3D map's aircraft has them
pub(super) const FRONT: Color32 = Color32::from_rgb(0xf2, 0x5f, 0x5c);

/// A point of the aircraft or the ground: x right, y forward, z up, in units of the drawing
type Point = [f32; 3];

/// The panel: the drawing as large as the panel lets it, the values under it
#[profiling::function]
pub fn ui(ui: &mut Ui, flight: &FlightLog, t: f64) {
    let attitude = attitude_at(flight, t);
    // The values across the panel's width, and the drawing in the height they leave
    let rows = attitude
        .as_ref()
        .map(|a| rows(ui, a, ui.available_width()))
        .unwrap_or_default();
    let row_height = ui.fonts_mut(|f| f.row_height(&theme::mono(11.0)));
    let readout = if rows.is_empty() {
        0.0
    } else {
        VALUES_GAP + rows.len() as f32 * (row_height + ROW_GAP)
    };
    let width = ui
        .available_width()
        .min((ui.available_height() - readout) / HEIGHT)
        .max(MIN_WIDTH);
    ui.vertical_centered(|ui| {
        drawing(ui, attitude, width);
        values(ui, &rows);
    });
}

/// The attitude of the aircraft and the gimbal at a time
fn attitude_at(flight: &FlightLog, t: f64) -> Option<Attitude> {
    let at = |channel| flight.value_at(channel, t).filter(|v| v.is_finite());
    let gimbal = at(Channel::Gimbal(Angle::Pitch)).zip(at(Channel::Gimbal(Angle::Yaw)));
    let position = |lat, lon| at(lat).zip(at(lon));
    let home = position(Channel::Latitude, Channel::Longitude)
        .zip(position(Channel::HomeLatitude, Channel::HomeLongitude))
        // Right over the home, it lies nowhere
        .filter(|(aircraft, home)| distance(*aircraft, *home) > 1.0)
        .map(|(aircraft, home)| bearing(aircraft, home));
    Some(Attitude {
        pitch: at(Channel::Attitude(Angle::Pitch))?,
        roll: at(Channel::Attitude(Angle::Roll))?,
        yaw: at(Channel::Attitude(Angle::Yaw))?,
        gimbal,
        home,
    })
}

/// The meters east and north from a position to another, in degrees, near enough to be flat
fn offset(from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
    const EARTH: f64 = 6_371_000.0;
    let east = (to.1 - from.1).to_radians() * from.0.to_radians().cos() * EARTH;
    let north = (to.0 - from.0).to_radians() * EARTH;
    (east, north)
}

fn distance(from: (f64, f64), to: (f64, f64)) -> f64 {
    let (east, north) = offset(from, to);
    east.hypot(north)
}

/// The bearing from a position to another, in degrees clockwise from north
fn bearing(from: (f64, f64), to: (f64, f64)) -> f64 {
    let (east, north) = offset(from, to);
    east.atan2(north).to_degrees().rem_euclid(360.0)
}

/// The size the drawing over the map is drawn for: its rim, ticks and fonts follow its size
const OVERLAY_SIZE: f32 = 120.0;
/// Over the map at that size, points per unit of the aircraft's drawing
const OVERLAY_SCALE: f32 = 27.0;
/// Meters within which an obstacle shows on the rim of the overlay, and turns red
const OBSTACLE_NEAR: f64 = 10.0;
const OBSTACLE_CLOSE: f64 = 4.0;

/// The drawing small over the map, a disc in `rect`, kept to what reads at that size:
/// a flat compass, seen from above and turned so that the heading points up, its cardinal points
/// and ticks inside its rim and the home on it; the aircraft in the middle, seen from behind as
/// in the panel, without the gimbal's camera, which the map shows. Nothing when the log has no
/// attitude.
pub fn overlay(ui: &Ui, rect: Rect, flight: &FlightLog, t: f64, obstacles: bool) {
    let Some(attitude) = attitude_at(flight, t) else {
        return;
    };
    let painter = ui.painter();
    let center = rect.center();
    let radius = rect.width().min(rect.height()) / 2.0;
    // Its parts by its size; small, the cardinal points but north leave
    let k = 2.0 * radius / OVERLAY_SIZE;
    let small = k < 0.7;
    painter.circle(
        center,
        radius - 0.5,
        theme::overlay(),
        Stroke::new(1.0, theme::line()),
    );
    // A bearing on the screen, the heading up
    let toward = |bearing: f64, r: f32| -> Pos2 {
        let a = (bearing - attitude.yaw).to_radians() as f32;
        center + vec2(a.sin(), -a.cos()) * r
    };
    let rim = radius - 9.0 * k;
    painter.circle_stroke(center, rim, Stroke::new(1.0, theme::line()));
    for tick in (0..360).step_by(15) {
        let bearing = f64::from(tick);
        let inner = if tick % 90 == 0 {
            rim - 6.0 * k
        } else {
            rim - 3.5 * k
        };
        painter.line_segment(
            [toward(bearing, inner), toward(bearing, rim)],
            Stroke::new(1.0, theme::ink_4()),
        );
    }
    let cardinals = [(0.0, "N"), (90.0, "E"), (180.0, "S"), (270.0, "W")];
    for (bearing, name) in cardinals.into_iter().take(if small { 1 } else { 4 }) {
        let color = if name == "N" {
            theme::ink()
        } else {
            theme::ink_2()
        };
        painter.text(
            toward(bearing, rim - 15.0 * k),
            Align2::CENTER_CENTER,
            name,
            theme::semibold((11.0 * k).clamp(8.0, 14.0)),
            color,
        );
    }
    // The heading, up
    painter.line_segment(
        [
            center - vec2(0.0, rim + 1.0),
            center - vec2(0.0, rim - 7.0 * k),
        ],
        Stroke::new(2.0, theme::ink_2()),
    );
    let view = View {
        center: center + vec2(0.0, 2.0 * k),
        scale: OVERLAY_SCALE * k,
    };
    aircraft(
        painter,
        &view,
        &Attitude {
            gimbal: None,
            ..attitude
        },
    );
    // The nearest obstacle on each side, an arc on the rim: amber within 10 m, red within 4 m,
    // with its distance
    let sides = [
        (Direction::Front, 0.0),
        (Direction::Right, 90.0),
        (Direction::Back, 180.0),
        (Direction::Left, 270.0),
    ];
    for (direction, angle) in sides.into_iter().filter(|_| obstacles) {
        let Some(distance) = flight
            .value_at(Channel::Obstacle(direction), t)
            .filter(|d| d.is_finite() && *d <= OBSTACLE_NEAR)
        else {
            continue;
        };
        let color = if distance <= OBSTACLE_CLOSE {
            theme::error()
        } else {
            theme::warning()
        };
        let band = rim + 4.5 * k;
        let points: Vec<Pos2> = (0..=12)
            .map(|i| {
                let a = (angle - 28.0 + 56.0 * f64::from(i) / 12.0).to_radians() as f32;
                center + vec2(a.sin(), -a.cos()) * band
            })
            .collect();
        painter.add(Shape::line(points, Stroke::new((4.0 * k).max(2.5), color)));
        let a = (angle as f32).to_radians();
        let at = center + vec2(a.sin(), -a.cos()) * band;
        let galley = painter.layout_no_wrap(
            format!("{distance:.1}"),
            theme::mono((9.5 * k).clamp(8.0, 12.0)),
            theme::panel(),
        );
        let pill = Rect::from_center_size(at, galley.size() + vec2(6.0, 2.0));
        painter.rect_filled(pill, CornerRadius::same(5), color);
        painter.galley(pill.min + vec2(3.0, 1.0), galley, theme::panel());
    }
    // What it shows, over it
    if let Some((response, pointer)) = hint::hovered(ui, rect, "attitude") {
        if pointer.distance(center) <= radius {
            let degrees = |v: f64| format!("{:.0}°", v.round());
            let mut values = vec![
                ("Heading", degrees(attitude.yaw.rem_euclid(360.0))),
                ("Pitch", degrees(attitude.pitch)),
                ("Roll", degrees(attitude.roll)),
            ];
            if let Some(home) = attitude.home {
                values.push(("Home", degrees(home.rem_euclid(360.0))));
            }
            for (direction, name) in [
                (Direction::Front, "Front"),
                (Direction::Right, "Right"),
                (Direction::Back, "Back"),
                (Direction::Left, "Left"),
            ] {
                let near = flight
                    .value_at(Channel::Obstacle(direction), t)
                    .filter(|d| obstacles && d.is_finite() && *d <= OBSTACLE_NEAR);
                if let Some(distance) = near {
                    values.push((name, format!("{distance:.1} m")));
                }
            }
            let hint = Hint {
                title: "Attitude",
                values,
                detail: None,
            };
            hint::show(
                ui,
                &response,
                Outline::Circle(center, radius + 1.0),
                Side::Above,
                6.0,
                hint,
            );
        }
    }
    // The home on the rim, over all
    if let Some(home) = attitude.home {
        let size = (8.0 * k).clamp(5.5, 10.0);
        let at = toward(home, radius - 4.5 * k);
        painter.circle(at, size, theme::warning(), Stroke::new(1.5, theme::panel()));
        painter.text(
            at,
            Align2::CENTER_CENTER,
            "H",
            theme::semibold(size * 1.25),
            theme::panel(),
        );
    }
}

/// Whether the log has an attitude to draw
pub fn has_attitude(flight: &FlightLog, t: f64) -> bool {
    attitude_at(flight, t).is_some()
}

fn drawing(ui: &mut Ui, attitude: Option<Attitude>, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, width * HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    let Some(attitude) = attitude else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No attitude in this log",
            theme::body(12.0),
            theme::ink_3(),
        );
        return;
    };
    paint(&painter, rect, &attitude);
}

/// The ring and the aircraft in `rect`, the names on the ring in a font that follows its size
fn paint(painter: &Painter, rect: Rect, attitude: &Attitude) {
    let view = View::new(rect);
    let font = (rect.width() * 0.05).clamp(8.5, 11.0);
    ring(painter, &view, attitude.yaw, attitude.home, font);
    aircraft(painter, &view, attitude);
}

/// The projection of the drawing into its rectangle
struct View {
    center: Pos2,
    scale: f32,
}

impl View {
    fn new(rect: Rect) -> Self {
        View {
            center: rect.center() - vec2(0.0, rect.width() * 0.03),
            scale: rect.width() * 0.27,
        }
    }

    /// A point on the screen, and its depth (larger is farther)
    fn project(&self, [x, y, z]: Point) -> (Pos2, f32) {
        let (sin, cos) = ELEVATION.sin_cos();
        let up = y * sin + z * cos;
        let depth = y * cos - z * sin;
        // A little perspective, so that the near side reads as near
        let perspective = 6.0 / (6.0 + depth);
        let at = self.center + vec2(x, -up) * self.scale * perspective;
        (at, depth)
    }

    /// Where the drawing is seen from, as its perspective puts it
    fn eye(&self) -> Point {
        let (sin, cos) = ELEVATION.sin_cos();
        [0.0, -6.0 * cos, 6.0 * sin]
    }

    fn at(&self, point: Point) -> Pos2 {
        self.project(point).0
    }
}

/// The level compass ring under the aircraft, turned so that its heading points ahead, with the
/// home where it lies, in a font of `font` points
fn ring(painter: &Painter, view: &View, yaw: f64, home: Option<f64>, font: f32) {
    let on_ring = |bearing: f64, radius: f32| -> Point {
        let relative = (bearing - yaw).to_radians() as f32;
        [relative.sin() * radius, relative.cos() * radius, GROUND]
    };
    let circle: Vec<Pos2> = (0..=72)
        .map(|i| view.at(on_ring(f64::from(i) * 5.0, RING)))
        .collect();
    painter.add(Shape::line(circle, Stroke::new(1.0, theme::line())));
    for tick in (0..360).step_by(30) {
        let bearing = f64::from(tick);
        let inner = if tick % 90 == 0 { 0.86 } else { 0.93 };
        painter.line_segment(
            [
                view.at(on_ring(bearing, RING * inner)),
                view.at(on_ring(bearing, RING)),
            ],
            Stroke::new(1.0, theme::ink_4()),
        );
    }
    for (bearing, name) in [(0.0, "N"), (90.0, "E"), (180.0, "S"), (270.0, "W")] {
        let color = if name == "N" {
            theme::ink()
        } else {
            theme::ink_3()
        };
        painter.text(
            view.at(on_ring(bearing, RING * 1.14)),
            Align2::CENTER_CENTER,
            name,
            theme::mono(font),
            color,
        );
    }
    // The home on the ring, in the color of the map's
    if let Some(bearing) = home {
        let at = view.at(on_ring(bearing, RING));
        let radius = font * 0.75;
        painter.circle(
            at,
            radius,
            theme::warning(),
            Stroke::new(1.5, theme::panel()),
        );
        painter.text(
            at,
            Align2::CENTER_CENTER,
            "H",
            theme::semibold(font * 0.95),
            theme::panel(),
        );
    }
    // The heading ahead, on the ring
    painter.line_segment(
        [
            view.at([0.0, RING * 0.8, GROUND]),
            view.at([0.0, RING * 1.02, GROUND]),
        ],
        Stroke::new(2.0, theme::ink_2()),
    );
}

/// The aircraft and the camera of its gimbal as the 3D map draws them: the same models, lit
/// alike, their triangles drawn from the farthest
fn aircraft(painter: &Painter, view: &View, attitude: &Attitude) {
    let tilt = tilt(attitude.pitch, attitude.roll);
    let mut triangles = Vec::new();
    add_triangles(
        &mut triangles,
        view,
        &aircraft_mesh(aircraft_colors()),
        &tilt,
    );
    if let Some((pitch, heading)) = attitude.gimbal {
        // On the aircraft, but turned by the gimbal alone, from the nose
        let [x, y, z, _] = tilt.transform(models::LENS);
        let camera = Mat4::translation([x, y, z])
            .mul(&Mat4::rotation_z(
                -((heading - attitude.yaw).to_radians() as f32),
            ))
            .mul(&Mat4::rotation_x(
                (pitch.to_radians() as f32).clamp(-1.6, 1.6),
            ));
        add_triangles(
            &mut triangles,
            view,
            &camera_mesh(rgba(theme::accent()), DEPTH),
            &camera,
        );
    }
    triangles.sort_by(|a, b| b.0.total_cmp(&a.0));
    painter.add(Shape::mesh(feathered(
        &triangles,
        1.0 / painter.pixels_per_point(),
    )));
}

/// A point on the screen, in hundredths of a point
type Key = (i32, i32);

/// Hashes the points of the edges: a multiply and a rotation for each number, quicker than the
/// standard hasher, which guards against keys chosen to collide that these can't be
#[derive(Default)]
struct EdgeHasher(u64);

impl Hasher for EdgeHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_i32(&mut self, i: i32) {
        self.write_u64(u64::from(i as u32));
    }

    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

/// The triangles in one mesh, in their order, with their outline smoothed as egui smooths its
/// shapes: past each edge of the outline, a pixel wide strip that fades out. The edges two
/// triangles share get none, or the seams between them would show.
fn feathered(triangles: &[Triangle], pixel: f32) -> egui::Mesh {
    // Edges by their ends on the screen, to a hundredth of a point: the models repeat their
    // vertices where their faces meet
    let key = |p: Pos2| -> Key { ((p.x * 100.0).round() as i32, (p.y * 100.0).round() as i32) };
    let edge = |a: Pos2, b: Pos2| {
        let (a, b) = (key(a), key(b));
        if a < b {
            (a, b)
        } else {
            (b, a)
        }
    };
    // How many triangles have each edge: hashed by a quick hasher, as it is at each frame
    let mut shared: HashMap<(Key, Key), u32, BuildHasherDefault<EdgeHasher>> =
        HashMap::with_capacity_and_hasher(triangles.len() * 3, BuildHasherDefault::default());
    for (_, corners) in triangles {
        for i in 0..3 {
            *shared
                .entry(edge(corners[i].0, corners[(i + 1) % 3].0))
                .or_default() += 1;
        }
    }
    let mut mesh = egui::Mesh::default();
    for (_, corners) in triangles {
        let first = mesh.vertices.len() as u32;
        for &(at, color) in corners {
            mesh.colored_vertex(at, color);
        }
        mesh.add_triangle(first, first + 1, first + 2);
        for i in 0..3 {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let ((a, color_a), (b, color_b)) = (corners[i], corners[j]);
            if shared[&edge(a, b)] > 1 {
                continue;
            }
            let along = b - a;
            if along.length_sq() < 1e-6 {
                continue;
            }
            // Away from the triangle's third corner
            let mut out = along.normalized().rot90();
            if out.dot(corners[k].0 - a) > 0.0 {
                out = -out;
            }
            let out = out * pixel;
            let start = mesh.vertices.len() as u32;
            mesh.colored_vertex(a, color_a);
            mesh.colored_vertex(b, color_b);
            mesh.colored_vertex(a + out, Color32::TRANSPARENT);
            mesh.colored_vertex(b + out, Color32::TRANSPARENT);
            mesh.add_triangle(start, start + 1, start + 2);
            mesh.add_triangle(start + 1, start + 3, start + 2);
        }
    }
    mesh
}

/// The rotation of the aircraft, in degrees: roll about its length, then pitch about its width
fn tilt(pitch: f64, roll: f64) -> Mat4 {
    Mat4::rotation_x(pitch.to_radians() as f32).mul(&Mat4::rotation_y(roll.to_radians() as f32))
}

/// The colors of the aircraft, here and on the 3D map: white, with red front arms
pub(super) fn aircraft_colors() -> AircraftColors {
    AircraftColors {
        front: rgba(FRONT),
        rear: [0xe6, 0xe8, 0xec, 0xff],
        body: [0xff, 0xff, 0xff, 0xff],
        edge: [0xc2, 0xc6, 0xcc, 0xff],
    }
}

fn rgba(color: Color32) -> [u8; 4] {
    color.to_srgba_unmultiplied()
}

/// A triangle on the screen: its depth, and each corner with its color
type Triangle = (f32, [(Pos2, Color32); 3]);

/// The longest edge of the triangles that are sorted, in units of the models: small enough that
/// sorting them by depth draws what is in front last, as a depth buffer would; and on the screen,
/// in points, at the least: finer would only make more of them, the small drawings over the map
/// thousands for nothing
const PIECE: f32 = 0.06;
const PIECE_POINTS: f32 = 10.0;

/// The triangles of a model placed by `model`, lit as the 3D map lights its models: half in the
/// shade, the rest as they face the light, which comes from behind the viewer, on the left, high.
/// Those of its volumes that face away are left out: they are hidden, and would be drawn over
/// what hides them when sorted by depth. The others are cut in pieces of [`PIECE`], or of
/// [`PIECE_POINTS`] on the screen where that is longer.
fn add_triangles(
    triangles: &mut Vec<Triangle>,
    view: &View,
    mesh: &Mesh<SolidVertex>,
    model: &Mat4,
) {
    let light = math::normalize([-0.45, -0.55, 0.7]);
    let eye = view.eye();
    let point = |p: [f32; 3]| {
        let [x, y, z, _] = model.transform(p);
        [x, y, z]
    };
    let origin = point([0.0; 3]);
    let piece = PIECE.max(PIECE_POINTS / view.scale);
    // Each vertex placed, its normal if it is lit, and its color in linear light
    let corners: Vec<(Point, Option<Point>, Rgba)> = mesh
        .vertices
        .iter()
        .map(|v| {
            let normal =
                (v.normal != [0.0; 3]).then(|| math::normalize(math::sub(point(v.normal), origin)));
            let [r, g, b, a] = v.color;
            let mut color = Rgba::from_srgba_unmultiplied(r, g, b, a);
            if let Some(normal) = normal {
                color = color * (0.5 + 0.6 * math::dot(normal, light).max(0.0));
                color = Rgba::from_rgba_premultiplied(
                    color.r(),
                    color.g(),
                    color.b(),
                    f32::from(a) / 255.0,
                );
            }
            (point(v.position), normal, color)
        })
        .collect();
    for indices in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = indices.map(|i| corners[i as usize]);
        if let (Some(na), Some(nb), Some(nc)) = (a.1, b.1, c.1) {
            let normal = math::add(math::add(na, nb), nc);
            let center = math::scale(math::add(math::add(a.0, b.0), c.0), 1.0 / 3.0);
            if math::dot(normal, math::sub(center, eye)) > 0.0 {
                continue;
            }
        }
        let longest = [(a.0, b.0), (b.0, c.0), (c.0, a.0)]
            .iter()
            .map(|&(p, q)| math::length(math::sub(q, p)))
            .fold(0.0, f32::max);
        let n = ((longest / piece).ceil() as usize).clamp(1, 16);
        // The point of the triangle `i` and `j` n-ths of the way to its second and third corners
        let at = |i: usize, j: usize| {
            let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
            let w = 1.0 - u - v;
            let position = [0, 1, 2].map(|k| a.0[k] * w + b.0[k] * u + c.0[k] * v);
            let (screen, depth) = view.project(position);
            let color = a.2 * w + b.2 * u + c.2 * v;
            (screen, depth, Color32::from(color))
        };
        let mut piece = |p: [(Pos2, f32, Color32); 3]| {
            triangles.push((
                (p[0].1 + p[1].1 + p[2].1) / 3.0,
                p.map(|(screen, _, color)| (screen, color)),
            ));
        };
        for i in 0..n {
            for j in 0..n - i {
                piece([at(i, j), at(i + 1, j), at(i, j + 1)]);
                if i + j + 1 < n {
                    piece([at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
    }
}

/// The values under the drawing: pitch, roll, heading and the gimbal's pitch
/// The values in rows of `width` at most: each value whole, as many on a row as fit
fn rows(ui: &Ui, attitude: &Attitude, width: f32) -> Vec<String> {
    // Signed, except 0: a small angle reads 0°, not -0° or +0°
    let signed = |v: f64| match v.round() {
        0.0 => "0°".to_owned(),
        v => format!("{v:+.0}°"),
    };
    let mut items = vec![
        format!("Pitch {}", signed(attitude.pitch)),
        format!("Roll {}", signed(attitude.roll)),
        format!("Heading {:03.0}°", attitude.yaw.round().rem_euclid(360.0)),
    ];
    if let Some((pitch, _)) = attitude.gimbal {
        items.push(format!("Gimbal {}", signed(pitch)));
    }
    let font = theme::mono(11.0);
    let gap = "   ";
    let fits = |row: &str| {
        let galley = ui
            .painter()
            .layout_no_wrap(row.to_owned(), font.clone(), theme::ink_2());
        galley.size().x <= width
    };
    let mut rows: Vec<String> = Vec::new();
    for item in items {
        match rows.last_mut() {
            Some(row) if fits(&format!("{row}{gap}{item}")) => {
                row.push_str(gap);
                row.push_str(&item);
            }
            _ => rows.push(item),
        }
    }
    rows
}

/// The rows of values under the drawing, each centered
fn values(ui: &mut Ui, rows: &[String]) {
    if rows.is_empty() {
        return;
    }
    ui.add_space(VALUES_GAP);
    ui.spacing_mut().item_spacing.y = ROW_GAP;
    for row in rows {
        let text = egui::RichText::new(row)
            .font(theme::mono(11.0))
            .color(theme::ink_2());
        ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn close(a: Point, b: Point) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    #[test]
    fn pitch_up_raises_the_nose_and_roll_right_lowers_the_right() {
        let apply = |m: Mat4, p: Point| {
            let [x, y, z, _] = m.transform(p);
            [x, y, z]
        };
        assert!(close(
            apply(tilt(90.0, 0.0), [0.0, 1.0, 0.0]),
            [0.0, 0.0, 1.0]
        ));
        assert!(close(
            apply(tilt(0.0, 90.0), [1.0, 0.0, 0.0]),
            [0.0, 0.0, -1.0]
        ));
    }

    #[test]
    fn bearings_go_clockwise_from_north() {
        let at = (48.0, 2.0);
        assert!(bearing(at, (48.001, 2.0)).abs() < 1e-6);
        assert!((bearing(at, (48.0, 2.001)) - 90.0).abs() < 1e-6);
        assert!((bearing(at, (47.999, 2.0)) - 180.0).abs() < 1e-6);
        assert!((distance(at, (48.001, 2.0)) - 111.2).abs() < 0.5);
    }

    #[test]
    fn the_near_side_is_drawn_lower_and_the_far_side_higher() {
        let view = View {
            center: pos2(0.0, 0.0),
            scale: 100.0,
        };
        let (near, near_depth) = view.project([0.0, -1.0, 0.0]);
        let (far, far_depth) = view.project([0.0, 1.0, 0.0]);
        assert!(near.y > far.y && near_depth < far_depth);
    }
}
