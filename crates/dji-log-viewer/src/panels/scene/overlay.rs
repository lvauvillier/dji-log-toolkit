//! What is drawn over the scene's image, by egui: a note while there is no scene; the
//! distances of the nearby obstacles by their arcs; and which point of the track a click picks.
//! The names of the map are in `labels`.

use egui::{vec2, Align2, CornerRadius, Pos2, Rect, Stroke};
use flight_model::Quantity;
use flight_scene::camera::FOV_Y;
use flight_scene::geo::Local;
use flight_scene::math::{self, Mat4};
use flight_scene::models::ARC_RADIUS;
use flight_scene::{OrbitCamera, Pose, Track, TrackShown};

use crate::theme;
use crate::ui::hint::{self, Hint, Outline, Side};
use crate::ui::widgets;
use crate::units::Units;

/// Points on the screen for a unit of the aircraft's model, as the scene draws it
const MODEL_POINTS: f32 = 24.0;

/// How far from the track a click still picks it, in points
const PICK_DISTANCE: f32 = 10.0;

/// A line of text in the middle of the view
pub(super) fn note(painter: &egui::Painter, rect: Rect, text: &str) {
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(13.0),
        theme::ink_3(),
    );
}

pub(super) fn pick(
    camera: &OrbitCamera,
    local: &Local,
    track: &Track,
    rect: Rect,
    pointer: Pos2,
    shown: TrackShown,
) -> Option<f64> {
    let size = [rect.width(), rect.height()];
    let placed = local.place(&track.origin);
    let shows = |t: f64| match shown {
        TrackShown::All => true,
        TrackShown::Until(until) => t <= until,
        TrackShown::Trail { now, seconds } => t <= now && t >= now - seconds,
        TrackShown::Hidden => false,
    };
    track
        .points
        .iter()
        .filter(|p| shows(p.t))
        .filter_map(|p| {
            let [x, y] = camera.project(placed.apply(p.position), size)?;
            Some((p.t, (rect.min + egui::vec2(x, y)).distance(pointer)))
        })
        .filter(|&(_, d)| d <= PICK_DISTANCE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(t, _)| t)
}

/// The distances of the nearby obstacles, each just out of the middle of its arc, which the
/// scene draws as part of the aircraft: in front, on the right, behind and on the left
pub(super) fn obstacles(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    camera: &OrbitCamera,
    pose: &Pose,
    sides: &[Option<(f64, egui::Color32)>; 4],
    units: Units,
) {
    let size = [rect.width(), rect.height()];
    let screen = |point: [f32; 3]| {
        camera
            .project(point, size)
            .map(|[x, y]| rect.min + vec2(x, y))
    };
    let Some(center) = screen(pose.position) else {
        return;
    };
    // Meters for a unit of the aircraft's model, which keeps its size on the screen whatever
    // its distance, as the scene draws it
    let distance = math::length(camera.from_eye(pose.position)).max(0.1);
    let unit = 2.0 * distance * (FOV_Y / 2.0).tan() / rect.height().max(1.0) * MODEL_POINTS;
    // Turned as the scene turns the model: its roll, its pitch, then its heading
    let turn = Mat4::rotation_z(-pose.yaw)
        .mul(&Mat4::rotation_x(pose.pitch))
        .mul(&Mat4::rotation_y(pose.roll));
    for (side, (distance, color)) in sides
        .iter()
        .enumerate()
        .filter_map(|(side, s)| Some((side, (*s)?)))
    {
        let angle = side as f32 * std::f32::consts::FRAC_PI_2;
        let r = ARC_RADIUS * unit;
        let [x, y, z, _] = turn.transform([angle.sin() * r, angle.cos() * r, 0.0]);
        let Some(mid) = screen(math::add(pose.position, [x, y, z])) else {
            continue;
        };
        let out = (mid - center).normalized();
        let text = format!(
            "{}{}",
            widgets::number(units.convert(Quantity::Length, distance), 1),
            units.unit(Quantity::Length)
        );
        let galley = painter.layout_no_wrap(text, theme::mono(10.0), theme::ink());
        let size = galley.size() + vec2(10.0, 4.0);
        let reach = (out.x * size.x).abs().max((out.y * size.y).abs()) / 2.0;
        let pill = Rect::from_center_size(mid + out * (reach + 9.0), size);
        painter.rect(
            pill,
            CornerRadius::same((pill.height() / 2.0) as u8),
            theme::overlay(),
            Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
        painter.galley(pill.min + vec2(5.0, 2.0), galley, theme::ink());
        let titles = [
            "Obstacle in front",
            "Obstacle on the right",
            "Obstacle behind",
            "Obstacle on the left",
        ];
        if let Some((response, _)) = hint::hovered(ui, pill, titles[side]) {
            let hint = Hint {
                title: titles[side],
                values: vec![(
                    "Distance",
                    format!(
                        "{} {}",
                        widgets::number(units.convert(Quantity::Length, distance), 1),
                        units.unit(Quantity::Length)
                    ),
                )],
                detail: None,
            };
            hint::show(ui, &response, Outline::Rect(pill), Side::Below, 6.0, hint);
        }
    }
}
