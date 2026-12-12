//! The obstacles around the aircraft at the playhead, as its sensors saw them: seen from above,
//! its nose up, an arc on each side at the distance of the nearest obstacle, amber within 10 m
//! and red within 4 m; under it, the obstacles above and below, and whether the aircraft was
//! braking or going around one.

use egui::{vec2, Align2, Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, Ui};
use flight_model::{Channel, Direction, Flag, FlightLog, Quantity, StateCategory};

use crate::theme;
use crate::ui::icons::Icon;
use crate::ui::widgets;
use crate::units::Units;

/// Meters the radar reaches, and within which an obstacle turns amber, then red
const REACH: f64 = 10.0;
const NEAR: f64 = 10.0;
const CLOSE: f64 = 4.0;
/// Radians each side of a sensor's direction its arc spans
const SPAN: f32 = 0.6;

/// The sides around the aircraft, clockwise from its nose
const SIDES: [(Direction, f32); 4] = [
    (Direction::Front, 0.0),
    (Direction::Right, 90.0),
    (Direction::Back, 180.0),
    (Direction::Left, 270.0),
];

/// Whether the flight has distances to obstacles
pub fn has_obstacles(flight: &FlightLog) -> bool {
    [
        Direction::Front,
        Direction::Back,
        Direction::Left,
        Direction::Right,
        Direction::Up,
        Direction::Down,
    ]
    .into_iter()
    .any(|direction| flight.has(Channel::Obstacle(direction)))
}

#[profiling::function]
pub fn ui(ui: &mut Ui, flight: &FlightLog, t: f64, units: Units) {
    if !has_obstacles(flight) {
        widgets::placeholder(
            ui,
            Icon::Proximity,
            "Proximity",
            "This log has no obstacle sensors",
        );
        return;
    }
    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, Sense::hover());
    let painter = ui.painter().with_clip_rect(area);
    let distance = |direction| {
        flight
            .value_at(Channel::Obstacle(direction), t)
            .filter(|d| d.is_finite() && *d > 0.0)
    };
    let written = |meters: f64| {
        format!(
            "{} {}",
            widgets::number(units.convert(Quantity::Length, meters), 1),
            units.unit(Quantity::Length)
        )
    };

    // The rows under the radar: above and below, then the flags
    let row = 22.0;
    let rows = 2.0 * row + 8.0;
    let side = (area.width() - 24.0)
        .min(area.height() - rows - 16.0)
        .clamp(80.0, 360.0);
    let radar = Rect::from_center_size(
        Pos2::new(area.center().x, area.top() + 8.0 + side / 2.0),
        vec2(side, side),
    );
    let center = radar.center();
    // Room for the distances outside the outer ring
    let outer = side / 2.0 - 22.0;
    let radius = |meters: f64| outer * (meters.min(REACH) / REACH) as f32;
    // Toward an angle clockwise from the nose, which is up
    let toward = |angle: f32, r: f32| center + vec2(angle.sin(), -angle.cos()) * r;

    // The rings, every 2.5 m, the outer one at its reach, with their distances
    for meters in [2.5, 5.0, 7.5, 10.0] {
        let strong = meters == 5.0 || meters == REACH;
        let ink = if strong { 0.16 } else { 0.08 };
        painter.circle_stroke(
            center,
            radius(meters),
            Stroke::new(1.0, theme::ink().gamma_multiply(ink)),
        );
        if strong {
            painter.text(
                toward(0.785, radius(meters)) + vec2(3.0, -3.0),
                Align2::LEFT_BOTTOM,
                written(meters),
                theme::mono(9.5),
                theme::ink_4(),
            );
        }
    }
    // The axes of the sensors, faint
    for (_, angle) in SIDES {
        let a = angle.to_radians();
        painter.line_segment(
            [toward(a, radius(1.2)), toward(a, outer)],
            Stroke::new(1.0, theme::ink().gamma_multiply(0.06)),
        );
    }
    aircraft(&painter, center, (outer * 0.11).clamp(8.0, 20.0));

    // Each side: an arc at the distance of its obstacle, else nothing seen within reach
    for (direction, angle) in SIDES {
        let a = angle.to_radians();
        let label_at = toward(a, outer + 13.0);
        let Some(meters) = distance(direction) else {
            painter.text(
                label_at,
                Align2::CENTER_CENTER,
                "—",
                theme::mono(10.0),
                theme::ink_4(),
            );
            continue;
        };
        let color = shade(meters);
        let r = radius(meters).max(radius(1.2));
        let points: Vec<Pos2> = (0..=32)
            .map(|i| toward(a - SPAN + 2.0 * SPAN * i as f32 / 32.0, r))
            .collect();
        if meters <= NEAR {
            // The sector up to it, faintly, then the arc
            let mut sector = vec![center];
            sector.extend(points.iter().copied());
            painter.add(Shape::convex_polygon(
                sector,
                color.gamma_multiply(0.08),
                Stroke::NONE,
            ));
            painter.add(Shape::line(points, Stroke::new(4.0, color)));
        } else {
            painter.add(Shape::line(
                points,
                Stroke::new(2.0, theme::ink().gamma_multiply(0.2)),
            ));
        }
        let ink = if meters <= NEAR {
            color
        } else {
            theme::ink_3()
        };
        painter.text(
            label_at,
            Align2::CENTER_CENTER,
            written(meters),
            theme::mono(10.5),
            ink,
        );
    }

    // Above and below, then what the aircraft did about them
    let mut y = radar.bottom() + 8.0;
    let left = area.center().x - side.min(260.0) / 2.0;
    let width = side.min(260.0);
    for (direction, name) in [(Direction::Up, "Above"), (Direction::Down, "Below")] {
        let line = Rect::from_min_size(Pos2::new(left, y), vec2(width, row));
        painter.text(
            line.left_center(),
            Align2::LEFT_CENTER,
            name,
            theme::body(12.0),
            theme::ink_3(),
        );
        let (text, ink) = match distance(direction) {
            Some(meters) if meters <= NEAR => (written(meters), shade(meters)),
            Some(meters) => (written(meters), theme::ink()),
            None => ("—".to_owned(), theme::ink_4()),
        };
        painter.text(
            line.right_center(),
            Align2::RIGHT_CENTER,
            text,
            theme::mono(12.0),
            ink,
        );
        y += row;
    }
    let on = |flag| {
        flight
            .state_at(Channel::Flag(flag), t)
            .is_some_and(|value| value.category == StateCategory::On)
    };
    let chips: Vec<(&str, Color32)> = [
        (Flag::Braking, "Braking", theme::error()),
        (Flag::AvoidingObstacle, "Avoiding", theme::warning()),
    ]
    .into_iter()
    .filter(|(flag, _, _)| on(*flag))
    .map(|(_, name, color)| (name, color))
    .collect();
    let mut x = left;
    for (name, color) in chips {
        let galley = painter.layout_no_wrap(name.to_owned(), theme::body(11.0), color);
        let chip = Rect::from_min_size(Pos2::new(x, y + 4.0), galley.size() + vec2(14.0, 6.0));
        painter.rect(
            chip,
            CornerRadius::same((chip.height() / 2.0) as u8),
            color.gamma_multiply(0.12),
            Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
        painter.galley(chip.min + vec2(7.0, 3.0), galley, color);
        x = chip.right() + 6.0;
    }
}

/// Amber within 10 m, red within 4 m
fn shade(meters: f64) -> Color32 {
    if meters <= CLOSE {
        theme::error()
    } else {
        theme::warning()
    }
}

/// The aircraft from above, its nose up: an X of arms, its propellers, the front ones in its
/// front color
fn aircraft(painter: &egui::Painter, center: Pos2, size: f32) {
    let colors = super::attitude::aircraft_colors();
    let rgba = |c: [u8; 4]| Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
    let (front, rear) = (rgba(colors.front), theme::ink_2());
    for (dx, dy, color) in [
        (-1.0, -1.0, front),
        (1.0, -1.0, front),
        (-1.0, 1.0, rear),
        (1.0, 1.0, rear),
    ] {
        let tip = center + vec2(dx, dy) * size * 0.75;
        painter.line_segment([center, tip], Stroke::new(2.0, color));
        painter.circle_stroke(tip, size * 0.45, Stroke::new(1.5, color));
    }
    painter.rect_filled(
        Rect::from_center_size(center, vec2(size * 0.55, size * 0.75)),
        CornerRadius::same(2),
        theme::ink(),
    );
}
