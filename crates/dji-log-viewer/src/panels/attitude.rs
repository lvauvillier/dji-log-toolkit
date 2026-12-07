//! The attitude of the aircraft at the playhead, drawn in 3D with the painter: seen from behind
//! and above, so that its pitch and roll always show, over a compass ring that turns with its
//! heading, and the camera of the gimbal as a pinhole

use std::collections::HashMap;

use egui::{vec2, Align2, Color32, Painter, Pos2, Rect, Rgba, Sense, Shape, Stroke, Ui};

use flight_model::{Angle, Channel, FlightLog};
use flight_scene::math::{self, Mat4};
use flight_scene::scene::{self, aircraft_mesh, camera_mesh, Mesh, SolidVertex};
use flight_scene::AircraftColors;

use crate::theme;

/// What is drawn, in degrees: pitch up and roll right positive, headings clockwise from north
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Attitude {
    pub pitch: f64,
    pub roll: f64,
    pub yaw: f64,
    /// Pitch and heading of the gimbal, when the log has them
    pub gimbal: Option<(f64, f64)>,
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
pub fn ui(ui: &mut Ui, flight: &FlightLog, t: f64) {
    let attitude = attitude_at(flight, t, false);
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

/// The attitude of the aircraft and the gimbal at a time; guessed across the gaps of the log with
/// `guess`
pub(super) fn attitude_at(flight: &FlightLog, t: f64, guess: bool) -> Option<Attitude> {
    let at = |channel| {
        if guess {
            flight.value_guessed_at(channel, t)
        } else {
            flight.value_at(channel, t)
        }
        .filter(|v| v.is_finite())
    };
    let gimbal = at(Channel::Gimbal(Angle::Pitch)).zip(at(Channel::Gimbal(Angle::Yaw)));
    Some(Attitude {
        pitch: at(Channel::Attitude(Angle::Pitch))?,
        roll: at(Channel::Attitude(Angle::Roll))?,
        yaw: at(Channel::Attitude(Angle::Yaw))?,
        gimbal,
    })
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
    let view = View::new(rect);
    ring(&painter, &view, attitude.yaw);
    aircraft(&painter, &view, &attitude);
}

/// The projection of the drawing into its rectangle, seen from `elevation` radians above the
/// horizon
struct View {
    center: Pos2,
    scale: f32,
    elevation: f32,
}

impl View {
    fn new(rect: Rect) -> Self {
        View {
            center: rect.center() - vec2(0.0, rect.width() * 0.03),
            scale: rect.width() * 0.27,
            elevation: ELEVATION,
        }
    }

    /// Seen from straight above, north up, as a map sees it
    fn top(center: Pos2, scale: f32) -> Self {
        View {
            center,
            scale,
            elevation: std::f32::consts::FRAC_PI_2,
        }
    }

    /// A point on the screen, and its depth (larger is farther)
    fn project(&self, [x, y, z]: Point) -> (Pos2, f32) {
        let (sin, cos) = self.elevation.sin_cos();
        let up = y * sin + z * cos;
        let depth = y * cos - z * sin;
        // A little perspective, so that the near side reads as near
        let perspective = 6.0 / (6.0 + depth);
        let at = self.center + vec2(x, -up) * self.scale * perspective;
        (at, depth)
    }

    /// Where the drawing is seen from, as its perspective puts it
    fn eye(&self) -> Point {
        let (sin, cos) = self.elevation.sin_cos();
        [0.0, -6.0 * cos, 6.0 * sin]
    }

    fn at(&self, point: Point) -> Pos2 {
        self.project(point).0
    }
}

/// The level compass ring under the aircraft, turned so that its heading points ahead
fn ring(painter: &Painter, view: &View, yaw: f64) {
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
            theme::mono(11.0),
            color,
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
    let triangles = shape(view, attitude, false, DEPTH);
    painter.add(Shape::mesh(feathered(
        &triangles,
        1.0 / painter.pixels_per_point(),
    )));
}

/// The aircraft on the 2D map, as on the 3D map and here, seen from above: turned to its heading,
/// tilted, its camera turned by the gimbal, `scale` points per unit of the model; faint as a
/// ghost below an opacity of 1, and with a shadow, so that it stands out on any map
pub(super) fn from_above(
    painter: &Painter,
    at: Pos2,
    scale: f32,
    attitude: &Attitude,
    opacity: f32,
) {
    let view = View::top(at, scale);
    let triangles = shape(&view, attitude, true, MAP_CAMERA);
    let pixel = 1.0 / painter.pixels_per_point();
    let shadow: Vec<Triangle> = triangles
        .iter()
        .map(|&(depth, corners)| {
            let color = Color32::from_black_alpha((60.0 * opacity) as u8);
            (depth, corners.map(|(p, _)| (p + SHADOW, color)))
        })
        .collect();
    painter.add(Shape::mesh(feathered(&shadow, pixel * 2.0)));
    let mut mesh = feathered(&triangles, pixel);
    if opacity < 1.0 {
        for vertex in &mut mesh.vertices {
            vertex.color = vertex.color.gamma_multiply(opacity);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// How far the picture of the camera is drawn from its lens on the map, as on the 3D map, and the
/// offset of the aircraft's shadow there, in points
const MAP_CAMERA: f32 = 1.4;
const SHADOW: egui::Vec2 = vec2(1.5, 2.5);

/// The aircraft and its camera as triangles on the screen, back to front: turned to its heading
/// with `turned`, else nose ahead
fn shape(view: &View, attitude: &Attitude, turned: bool, depth: f32) -> Vec<Triangle> {
    let turn = if turned {
        Mat4::rotation_z(-(attitude.yaw.to_radians() as f32))
    } else {
        Mat4::IDENTITY
    };
    let placed = turn.mul(&tilt(attitude.pitch, attitude.roll));
    let mut triangles = Vec::new();
    add_triangles(
        &mut triangles,
        view,
        &aircraft_mesh(aircraft_colors()),
        &placed,
    );
    if let Some((pitch, heading)) = attitude.gimbal {
        // On the aircraft, but turned by the gimbal alone: from the nose, or from the north
        let from = if turned { 0.0 } else { attitude.yaw };
        let [x, y, z, _] = placed.transform(scene::LENS);
        let camera = Mat4::translation([x, y, z])
            .mul(&Mat4::rotation_z(-((heading - from).to_radians() as f32)))
            .mul(&Mat4::rotation_x(
                (pitch.to_radians() as f32).clamp(-1.6, 1.6),
            ));
        add_triangles(
            &mut triangles,
            view,
            &camera_mesh(rgba(theme::accent()), depth),
            &camera,
        );
    }
    triangles.sort_by(|a, b| b.0.total_cmp(&a.0));
    triangles
}

/// A point on the screen, in hundredths of a point
type Key = (i32, i32);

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
    let mut shared: HashMap<(Key, Key), u32> = HashMap::new();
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
/// sorting them by depth draws what is in front last, as a depth buffer would
const PIECE: f32 = 0.06;

/// The triangles of a model placed by `model`, lit as the 3D map lights its models: half in the
/// shade, the rest as they face the light, which comes from behind the viewer, on the left, high.
/// Those of its volumes that face away are left out: they are hidden, and would be drawn over
/// what hides them when sorted by depth. The others are cut in pieces of [`PIECE`].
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
        let n = ((longest / PIECE).ceil() as usize).clamp(1, 16);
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
    fn the_near_side_is_drawn_lower_and_the_far_side_higher() {
        let view = View {
            center: pos2(0.0, 0.0),
            scale: 100.0,
            elevation: ELEVATION,
        };
        let (near, near_depth) = view.project([0.0, -1.0, 0.0]);
        let (far, far_depth) = view.project([0.0, 1.0, 0.0]);
        assert!(near.y > far.y && near_depth < far_depth);
    }

    #[test]
    fn from_above_north_is_up_and_the_top_is_nearest() {
        let view = View::top(pos2(0.0, 0.0), 100.0);
        let north = view.at([0.0, 1.0, 0.0]);
        let east = view.at([1.0, 0.0, 0.0]);
        assert!(north.y < -99.0 && north.x.abs() < 1e-3);
        assert!(east.x > 99.0 && east.y.abs() < 1e-3);
        assert!(view.project([0.0, 0.0, 1.0]).1 < view.project([0.0, 0.0, -1.0]).1);
    }
}
