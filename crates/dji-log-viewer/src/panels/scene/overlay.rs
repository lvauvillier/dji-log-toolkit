//! What is drawn over the scene's image, by egui: a note while there is no scene; and which
//! point of the track a click picks. The names of the map are in `labels`.

use egui::{Align2, Pos2, Rect};
use flight_scene::{OrbitCamera, Track, TrackShown};

use crate::theme;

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
    track: &Track,
    rect: Rect,
    pointer: Pos2,
    shown: TrackShown,
) -> Option<f64> {
    let size = [rect.width(), rect.height()];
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
            let [x, y] = camera.project(p.position, size)?;
            Some((p.t, (rect.min + egui::vec2(x, y)).distance(pointer)))
        })
        .filter(|&(_, d)| d <= PICK_DISTANCE)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(t, _)| t)
}
