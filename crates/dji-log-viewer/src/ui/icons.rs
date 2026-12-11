//! Line icons drawn as vectors on a 24-unit grid, so they stay sharp at any size and need no
//! font or image.

use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Open,
    Play,
    Pause,
    Previous,
    Next,
    Map,
    Chart,
    Gauge,
    List,
    Warning,
    /// A plus, to add
    Add,
    /// A frame split in panels, for a layout of the user's own
    Layout,
    /// Arrows out to the corners, to show alone
    Maximize,
    /// Arrows in from the corners, to show among the others again
    Restore,
    Close,
    Aircraft,
    Fit,
    /// Lanes of spans, for the states
    Lanes,
    /// Sliders, for the settings
    Settings,
    Battery,
    /// Two sticks in their gates
    Sticks,
    /// A crosshair, for the position and the signals
    Navigation,
    /// An i in a circle, for the details
    Info,
    /// An arrow out of a tray, to export
    Export,
    /// A minus, to take away
    Remove,
    /// Sheets stacked, for what a map shows
    Layers,
    /// A film camera, for how a view's camera moves
    Camera,
    /// A key, for what opens the encrypted logs
    Key,
    /// Arcs over a dot, for the obstacles around the aircraft
    Proximity,
    /// A grid of cells, for the frames
    Table,
    /// A tick, for what is done or set
    Check,
}

/// Paints `icon` in the square `rect`. A translucent color is first made opaque over the panel
/// background, so that the overlapping shapes of an icon don't show.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let color = crate::theme::over(color, crate::theme::bg());
    let scale = rect.width().min(rect.height()) / 24.0;
    let origin = rect.center() - vec2(12.0, 12.0) * scale;
    let p = |x: f32, y: f32| -> Pos2 { origin + vec2(x, y) * scale };
    let stroke = Stroke::new((1.75 * scale).max(1.0), color);
    let line =
        |points: &[(f32, f32)]| Shape::line(points.iter().map(|&(x, y)| p(x, y)).collect(), stroke);
    let closed = |points: &[(f32, f32)]| {
        Shape::closed_line(points.iter().map(|&(x, y)| p(x, y)).collect(), stroke)
    };
    let filled = |points: &[(f32, f32)]| {
        Shape::convex_polygon(
            points.iter().map(|&(x, y)| p(x, y)).collect(),
            color,
            Stroke::NONE,
        )
    };
    let dot = |x: f32, y: f32, r: f32| Shape::circle_filled(p(x, y), r * scale, color);
    let ring = |x: f32, y: f32, r: f32| Shape::circle_stroke(p(x, y), r * scale, stroke);

    let shapes = match icon {
        Icon::Open => vec![closed(&[
            (3.0, 6.0),
            (9.0, 6.0),
            (11.0, 8.5),
            (21.0, 8.5),
            (21.0, 19.0),
            (3.0, 19.0),
        ])],
        Icon::Play => vec![filled(&[(7.0, 4.5), (19.5, 12.0), (7.0, 19.5)])],
        Icon::Pause => vec![
            filled(&[(6.5, 5.0), (10.0, 5.0), (10.0, 19.0), (6.5, 19.0)]),
            filled(&[(14.0, 5.0), (17.5, 5.0), (17.5, 19.0), (14.0, 19.0)]),
        ],
        Icon::Previous => vec![
            filled(&[(19.0, 5.5), (19.0, 18.5), (9.0, 12.0)]),
            line(&[(6.0, 5.5), (6.0, 18.5)]),
        ],
        Icon::Next => vec![
            filled(&[(5.0, 5.5), (15.0, 12.0), (5.0, 18.5)]),
            line(&[(18.0, 5.5), (18.0, 18.5)]),
        ],
        Icon::Map => vec![
            closed(&[
                (3.0, 6.0),
                (9.0, 4.0),
                (15.0, 6.0),
                (21.0, 4.0),
                (21.0, 18.0),
                (15.0, 20.0),
                (9.0, 18.0),
                (3.0, 20.0),
            ]),
            line(&[(9.0, 4.0), (9.0, 18.0)]),
            line(&[(15.0, 6.0), (15.0, 20.0)]),
        ],
        Icon::Chart => vec![
            line(&[(3.0, 3.0), (3.0, 21.0), (21.0, 21.0)]),
            line(&[(6.5, 16.0), (10.5, 10.5), (14.0, 13.5), (20.0, 6.0)]),
        ],
        Icon::Proximity => {
            // Two arcs in front of the aircraft, and one behind
            let arc = |r: f32, from: f32, to: f32| {
                let points: Vec<(f32, f32)> = (0..=12)
                    .map(|i| {
                        let a = (from + (to - from) * i as f32 / 12.0).to_radians();
                        (12.0 + a.sin() * r, 14.0 - a.cos() * r)
                    })
                    .collect();
                line(&points)
            };
            vec![
                dot(12.0, 14.0, 2.0),
                arc(5.5, -45.0, 45.0),
                arc(10.0, -40.0, 40.0),
                arc(5.5, 140.0, 220.0),
            ]
        }
        Icon::Key => vec![
            ring(8.0, 12.0, 4.5),
            line(&[(12.5, 12.0), (21.0, 12.0)]),
            line(&[(17.0, 12.0), (17.0, 15.5)]),
            line(&[(20.0, 12.0), (20.0, 15.0)]),
        ],
        Icon::Settings => vec![
            line(&[(3.0, 6.0), (21.0, 6.0)]),
            line(&[(3.0, 12.0), (21.0, 12.0)]),
            line(&[(3.0, 18.0), (21.0, 18.0)]),
            dot(15.0, 6.0, 2.6),
            dot(8.0, 12.0, 2.6),
            dot(17.0, 18.0, 2.6),
        ],
        Icon::Lanes => vec![
            line(&[(3.0, 6.0), (9.0, 6.0)]),
            line(&[(12.0, 6.0), (21.0, 6.0)]),
            line(&[(3.0, 12.0), (15.0, 12.0)]),
            line(&[(18.0, 12.0), (21.0, 12.0)]),
            line(&[(3.0, 18.0), (6.0, 18.0)]),
            line(&[(9.0, 18.0), (21.0, 18.0)]),
        ],
        Icon::Battery => vec![
            closed(&[(3.0, 7.5), (19.0, 7.5), (19.0, 16.5), (3.0, 16.5)]),
            line(&[(21.5, 10.5), (21.5, 13.5)]),
            filled(&[(6.0, 10.5), (12.0, 10.5), (12.0, 13.5), (6.0, 13.5)]),
        ],
        Icon::Sticks => vec![
            ring(7.0, 12.0, 5.0),
            ring(17.0, 12.0, 5.0),
            dot(7.0, 10.0, 1.6),
            dot(18.5, 12.5, 1.6),
        ],
        Icon::Navigation => vec![
            ring(12.0, 12.0, 6.5),
            line(&[(12.0, 2.5), (12.0, 7.0)]),
            line(&[(12.0, 17.0), (12.0, 21.5)]),
            line(&[(2.5, 12.0), (7.0, 12.0)]),
            line(&[(17.0, 12.0), (21.5, 12.0)]),
            dot(12.0, 12.0, 1.5),
        ],
        Icon::Export => vec![
            line(&[(12.0, 15.0), (12.0, 4.0)]),
            line(&[(8.0, 8.0), (12.0, 4.0), (16.0, 8.0)]),
            line(&[(4.0, 13.0), (4.0, 20.0), (20.0, 20.0), (20.0, 13.0)]),
        ],
        Icon::Check => vec![line(&[(5.0, 12.5), (10.0, 17.5), (19.0, 7.0)])],
        Icon::Table => vec![
            closed(&[(3.5, 4.5), (20.5, 4.5), (20.5, 19.5), (3.5, 19.5)]),
            line(&[(3.5, 9.5), (20.5, 9.5)]),
            line(&[(3.5, 14.5), (20.5, 14.5)]),
            line(&[(9.5, 4.5), (9.5, 19.5)]),
        ],
        Icon::Info => vec![
            ring(12.0, 12.0, 9.0),
            line(&[(12.0, 11.0), (12.0, 16.5)]),
            dot(12.0, 7.8, 1.3),
        ],
        Icon::Gauge => vec![
            Shape::line(arc(p(12.0, 14.0), 9.0 * scale, 200.0, 340.0), stroke),
            line(&[(12.0, 14.0), (16.0, 9.0)]),
            dot(12.0, 14.0, 1.5),
        ],
        Icon::List => vec![
            line(&[(9.0, 6.0), (21.0, 6.0)]),
            line(&[(9.0, 12.0), (21.0, 12.0)]),
            line(&[(9.0, 18.0), (21.0, 18.0)]),
            dot(4.5, 6.0, 1.3),
            dot(4.5, 12.0, 1.3),
            dot(4.5, 18.0, 1.3),
        ],
        Icon::Warning => vec![
            closed(&[(12.0, 3.5), (21.5, 20.0), (2.5, 20.0)]),
            line(&[(12.0, 9.5), (12.0, 14.0)]),
            dot(12.0, 17.0, 1.2),
        ],
        Icon::Add => vec![
            line(&[(12.0, 5.0), (12.0, 19.0)]),
            line(&[(5.0, 12.0), (19.0, 12.0)]),
        ],
        Icon::Layout => vec![
            closed(&[(3.5, 4.5), (20.5, 4.5), (20.5, 19.5), (3.5, 19.5)]),
            line(&[(10.5, 4.5), (10.5, 19.5)]),
            line(&[(10.5, 12.0), (20.5, 12.0)]),
        ],
        Icon::Maximize => vec![
            line(&[(14.0, 10.0), (20.0, 4.0)]),
            line(&[(14.5, 4.0), (20.0, 4.0), (20.0, 9.5)]),
            line(&[(10.0, 14.0), (4.0, 20.0)]),
            line(&[(4.0, 14.5), (4.0, 20.0), (9.5, 20.0)]),
        ],
        Icon::Restore => vec![
            line(&[(20.0, 4.0), (14.0, 10.0)]),
            line(&[(14.0, 4.5), (14.0, 10.0), (19.5, 10.0)]),
            line(&[(4.0, 20.0), (10.0, 14.0)]),
            line(&[(4.5, 14.0), (10.0, 14.0), (10.0, 19.5)]),
        ],
        Icon::Close => vec![
            line(&[(6.0, 6.0), (18.0, 18.0)]),
            line(&[(18.0, 6.0), (6.0, 18.0)]),
        ],
        Icon::Aircraft => vec![
            line(&[(7.0, 7.0), (17.0, 17.0)]),
            line(&[(17.0, 7.0), (7.0, 17.0)]),
            ring(5.5, 5.5, 3.0),
            ring(18.5, 5.5, 3.0),
            ring(5.5, 18.5, 3.0),
            ring(18.5, 18.5, 3.0),
            filled(&[(10.0, 10.0), (14.0, 10.0), (14.0, 14.0), (10.0, 14.0)]),
        ],
        Icon::Remove => vec![line(&[(5.0, 12.0), (19.0, 12.0)])],
        Icon::Layers => vec![
            closed(&[(12.0, 4.0), (21.0, 9.0), (12.0, 14.0), (3.0, 9.0)]),
            line(&[(3.0, 13.5), (12.0, 18.5), (21.0, 13.5)]),
        ],
        Icon::Camera => vec![
            closed(&[(3.0, 7.0), (15.0, 7.0), (15.0, 17.0), (3.0, 17.0)]),
            closed(&[(15.0, 10.5), (21.0, 7.5), (21.0, 16.5), (15.0, 13.5)]),
        ],
        Icon::Fit => vec![
            line(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]),
            line(&[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)]),
            line(&[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)]),
            line(&[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)]),
            ring(12.0, 12.0, 2.5),
        ],
    };
    painter.extend(shapes);
}

/// Points of an arc, angles in degrees clockwise from the right (screen y goes down)
fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    const STEPS: usize = 24;
    (0..=STEPS)
        .map(|i| {
            let angle = (from + (to - from) * i as f32 / STEPS as f32).to_radians();
            pos2(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            )
        })
        .collect()
}
