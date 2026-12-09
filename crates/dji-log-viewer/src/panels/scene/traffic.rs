//! The manned aircraft around the drone, received by ADS-B, drawn over the scene in 2D and 3D: a
//! small plane turned to its heading, at its height, named with its height above the drone. The
//! reports come every second or two, but often repeat an aircraft's last position for several
//! of them: an aircraft glides from one position it was reported at to the next different one,
//! as long as it is received; after its last, it goes on along its heading at its speed, then is
//! gone a few seconds after it is no longer received. One out of the view is shown by an arrow on
//! the view's edge, toward it.

use egui::{vec2, Align2, CornerRadius, Pos2, Rect, Shape, Stroke};
use flight_model::{Channel, FlightLog, Quantity, Traffic, TrafficReport, TRAFFIC_HOLD};
use flight_scene::{Ground, OrbitCamera};

use crate::theme::{self, Hue};
use crate::ui::hint::{self, Hint, Outline, Side};
use crate::ui::widgets;
use crate::units::Units;

/// Two reports of an aircraft further apart than this, in seconds, are not joined: it was not
/// received in between
const GAP: f64 = 10.0;
/// How far back and ahead of the time the reports are looked at, in seconds: further than the
/// longest an aircraft's position stays the same in the logs
const REACH: f64 = 60.0;
/// Meters per degree of latitude
const METERS_PER_DEGREE: f64 = 111_320.0;
/// The half length of a plane on the screen, in points
const PLANE: f32 = 9.0;
/// Room kept between the arrows and the view's edges, in points: clear of the bars at the top
/// and the bottom, and of the controls down the right side
const EDGE: egui::Margin = egui::Margin {
    left: 28,
    right: 84,
    top: 64,
    bottom: 72,
};

/// An aircraft at a time, as drawn
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Plane {
    pub icao: String,
    pub latitude: f64,
    pub longitude: f64,
    /// Meters above the takeoff, as the scene measures heights
    pub height: f64,
    /// Meters above the drone at that time
    pub relative_altitude: f64,
    pub altitude: Option<f64>,
    pub heading: f64,
    pub speed: Option<f64>,
    pub distance: f64,
    pub warning_level: u8,
}

/// The aircraft at `t`: each between its report before and its report after, or carried on from
/// its last one for a few seconds
pub(super) fn planes(flight: &FlightLog, t: f64) -> Vec<Plane> {
    let drone = |t: f64| {
        flight
            .value_guessed_at(Channel::HeightAboveTakeoff, t)
            .filter(|h| h.is_finite())
            .unwrap_or(0.0)
    };
    at(&flight.traffic, t, &drone)
}

/// As [`planes`], with the drone's height above the takeoff at a time
fn at(reports: &[TrafficReport], t: f64, drone: &dyn Fn(f64) -> f64) -> Vec<Plane> {
    let from = reports.partition_point(|r| r.t < t - REACH);
    let to = reports.partition_point(|r| r.t <= t + REACH);
    let near = &reports[from..to];
    // The aircraft received at `t` or a few seconds before, the most recent first
    let index = near.partition_point(|r| r.t <= t);
    let mut planes: Vec<Plane> = Vec::new();
    for report in near[..index]
        .iter()
        .rev()
        .take_while(|r| t - r.t <= TRAFFIC_HOLD)
    {
        for aircraft in &report.aircraft {
            if planes.iter().any(|p| p.icao == aircraft.icao) {
                continue;
            }
            if let Some(plane) = follow(near, &aircraft.icao, t, drone) {
                planes.push(plane);
            }
        }
    }
    planes
}

/// An aircraft at `t` from its reports: between the positions it was reported at, each where it
/// first was, while it was received without a gap; else on from the last one
fn follow(
    reports: &[TrafficReport],
    icao: &str,
    t: f64,
    drone: &dyn Fn(f64) -> f64,
) -> Option<Plane> {
    // Its reports while it was received without a gap, around `t`
    let seen: Vec<(f64, &Traffic)> = reports
        .iter()
        .filter_map(|r| Some((r.t, r.aircraft.iter().find(|a| a.icao == icao)?)))
        .collect();
    let index = seen.partition_point(|(rt, _)| *rt <= t).checked_sub(1)?;
    let mut start = index;
    while start > 0 && seen[start].0 - seen[start - 1].0 <= GAP {
        start -= 1;
    }
    let mut end = index;
    while end + 1 < seen.len() && seen[end + 1].0 - seen[end].0 <= GAP {
        end += 1;
    }
    let run = &seen[start..=end];
    // Where its position changed: a repeated one is its last known, not where it is
    let moved = |i: usize| {
        i == 0
            || run[i].1.latitude != run[i - 1].1.latitude
            || run[i].1.longitude != run[i - 1].1.longitude
    };
    let keys: Vec<(f64, &Traffic)> = (0..run.len())
        .filter(|&i| moved(i))
        .map(|i| run[i])
        .collect();
    let key = keys.partition_point(|(kt, _)| *kt <= t).checked_sub(1)?;
    Some(match keys.get(key + 1) {
        Some(&next) => between(keys[key], next, t, drone),
        None => onward(keys[key], t, drone),
    })
}

/// An aircraft between two of its reports
fn between(
    (t0, a): (f64, &Traffic),
    (t1, b): (f64, &Traffic),
    t: f64,
    drone: &dyn Fn(f64) -> f64,
) -> Plane {
    let f = ((t - t0) / (t1 - t0).max(f64::EPSILON)).clamp(0.0, 1.0);
    let lerp = |x: f64, y: f64| x + (y - x) * f;
    // The short way round
    let turn = (b.heading - a.heading + 540.0).rem_euclid(360.0) - 180.0;
    let (h0, h1) = (
        drone(t0) + a.relative_altitude,
        drone(t1) + b.relative_altitude,
    );
    let height = lerp(h0, h1);
    Plane {
        icao: a.icao.clone(),
        latitude: lerp(a.latitude, b.latitude),
        longitude: lerp(a.longitude, b.longitude),
        height,
        relative_altitude: height - drone(t),
        altitude: a.altitude.zip(b.altitude).map(|(x, y)| lerp(x, y)),
        heading: (a.heading + turn * f).rem_euclid(360.0),
        speed: a.speed.zip(b.speed).map(|(x, y)| lerp(x, y)).or(a.speed),
        distance: lerp(a.distance, b.distance),
        warning_level: if f < 0.5 {
            a.warning_level
        } else {
            b.warning_level
        },
    }
}

/// An aircraft after its last report: on along its heading at its speed, where known
fn onward((t0, a): (f64, &Traffic), t: f64, drone: &dyn Fn(f64) -> f64) -> Plane {
    let meters = a.speed.unwrap_or(0.0) * (t - t0).max(0.0);
    let heading = a.heading.to_radians();
    let north = meters * heading.cos();
    let east = meters * heading.sin();
    let latitude = a.latitude + north / METERS_PER_DEGREE;
    let longitude =
        a.longitude + east / (METERS_PER_DEGREE * a.latitude.to_radians().cos().max(0.01));
    let height = drone(t0) + a.relative_altitude;
    Plane {
        icao: a.icao.clone(),
        latitude,
        longitude,
        height,
        relative_altitude: height - drone(t),
        altitude: a.altitude,
        heading: a.heading,
        speed: a.speed,
        distance: a.distance,
        warning_level: a.warning_level,
    }
}

/// The color of an aircraft: as the others, amber or red as its warning rises
fn color(plane: &Plane) -> egui::Color32 {
    match plane.warning_level {
        0..=1 => theme::hue(Hue::Purple),
        2 => theme::warning(),
        _ => theme::error(),
    }
}

/// Draws the aircraft over the scene in `rect`
pub(super) fn draw(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    camera: &OrbitCamera,
    ground: &Ground,
    planes: &[Plane],
    units: Units,
) {
    let size = [rect.width(), rect.height()];
    let screen = |lat: f64, lon: f64, height: f64| {
        camera
            .project(ground.position(lat, lon, height as f32), size)
            .map(|[x, y]| rect.min + vec2(x, y))
    };
    let inside = rect - EDGE;
    for plane in planes {
        let Some(at) = screen(plane.latitude, plane.longitude, plane.height) else {
            continue;
        };
        let color = color(plane);
        if !rect.contains(at) {
            arrow(painter, inside, at, plane, color, units);
            continue;
        }
        // Its heading on the screen: toward a point a little ahead of it
        let heading = plane.heading.to_radians();
        let ahead = 50.0 / METERS_PER_DEGREE;
        let toward = screen(
            plane.latitude + ahead * heading.cos(),
            plane.longitude + ahead * heading.sin() / plane.latitude.to_radians().cos().max(0.01),
            plane.height,
        )
        .map_or(vec2(0.0, -1.0), |p| (p - at).normalized());
        let toward = if toward.is_finite() && toward.length() > 0.5 {
            toward
        } else {
            vec2(0.0, -1.0)
        };
        silhouette(painter, at, toward, color);

        let text = format!("{} {}", plane.icao.to_uppercase(), height(plane, units));
        let galley = painter.layout_no_wrap(text, theme::mono(10.0), theme::ink());
        let pill_size = galley.size() + vec2(10.0, 4.0);
        // On its right, or on its left where it would leave the view
        let left = at.x + PLANE + 4.0 + pill_size.x > rect.right() - 4.0;
        let pill_x = if left {
            at.x - PLANE - 4.0 - pill_size.x
        } else {
            at.x + PLANE + 4.0
        };
        let pill = Rect::from_min_size(egui::pos2(pill_x, at.y - pill_size.y / 2.0), pill_size);
        painter.rect(
            pill,
            CornerRadius::same((pill.height() / 2.0) as u8),
            theme::overlay(),
            Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
        painter.galley(pill.min + vec2(5.0, 2.0), galley, theme::ink());

        let area = Rect::from_center_size(at, egui::Vec2::splat(2.0 * PLANE)).union(pill);
        if let Some((response, _)) = hint::hovered(ui, area, &format!("traffic {}", plane.icao)) {
            hint::show(
                ui,
                &response,
                Outline::Rect(area.expand(2.0)),
                Side::Below,
                6.0,
                details(plane, units),
            );
        }
    }
}

/// A plane seen from above, its nose toward `toward`, in its color with a dark rim
fn silhouette(painter: &egui::Painter, at: Pos2, toward: egui::Vec2, color: egui::Color32) {
    let side = vec2(-toward.y, toward.x);
    let p = |forward: f32, right: f32| at + toward * forward * PLANE + side * right * PLANE;
    let rim = Stroke::new(1.0, theme::overlay());
    let parts = [
        // The body
        vec![
            p(1.0, 0.0),
            p(0.7, 0.13),
            p(-0.8, 0.1),
            p(-0.8, -0.1),
            p(0.7, -0.13),
        ],
        // The wings
        vec![p(0.25, 0.0), p(-0.2, 0.95), p(-0.35, 0.95), p(-0.15, 0.0)],
        vec![p(0.25, 0.0), p(-0.15, 0.0), p(-0.35, -0.95), p(-0.2, -0.95)],
        // The tail
        vec![p(-0.6, 0.0), p(-0.95, 0.38), p(-1.0, 0.38), p(-0.85, 0.0)],
        vec![p(-0.6, 0.0), p(-0.85, 0.0), p(-1.0, -0.38), p(-0.95, -0.38)],
    ];
    for part in parts {
        painter.add(Shape::convex_polygon(part, color, rim));
    }
}

/// An aircraft out of the view: an arrow on the edge toward it, with its distance
fn arrow(
    painter: &egui::Painter,
    inside: Rect,
    at: Pos2,
    plane: &Plane,
    color: egui::Color32,
    units: Units,
) {
    let center = inside.center();
    let way = at - center;
    if !way.is_finite() || way.length() < 1.0 {
        return;
    }
    let way = way.normalized();
    // Where the line from the middle toward it leaves the view
    let reach = |half: f32, d: f32| {
        if d.abs() < 1e-6 {
            f32::INFINITY
        } else {
            half / d.abs()
        }
    };
    let s = reach(inside.width() / 2.0, way.x).min(reach(inside.height() / 2.0, way.y));
    let tip = center + way * s;
    let side = vec2(-way.y, way.x);
    painter.add(Shape::convex_polygon(
        vec![
            tip + way * 6.0,
            tip - way * 4.0 + side * 5.0,
            tip - way * 4.0 - side * 5.0,
        ],
        color,
        Stroke::new(1.0, theme::overlay()),
    ));
    let (distance, unit) = units.distance(plane.distance);
    let text = format!("{} {unit}", widgets::number(distance, 1));
    let anchor = tip - way * 10.0;
    let align = Align2([
        if way.x > 0.3 {
            egui::Align::Max
        } else if way.x < -0.3 {
            egui::Align::Min
        } else {
            egui::Align::Center
        },
        if way.y > 0.3 {
            egui::Align::Max
        } else if way.y < -0.3 {
            egui::Align::Min
        } else {
            egui::Align::Center
        },
    ]);
    let galley = painter.layout_no_wrap(text, theme::mono(9.5), theme::ink());
    let size = galley.size() + vec2(8.0, 2.0);
    let pill = align.anchor_size(anchor, size);
    painter.rect(
        pill,
        CornerRadius::same((pill.height() / 2.0) as u8),
        theme::overlay(),
        Stroke::new(1.0, color),
        egui::StrokeKind::Inside,
    );
    painter.galley(pill.min + vec2(4.0, 1.0), galley, theme::ink());
}

/// Its height above the drone, signed, in the user's units
fn height(plane: &Plane, units: Units) -> String {
    let value = units.convert(Quantity::Length, plane.relative_altitude);
    let sign = if value >= 0.0 { "+" } else { "" };
    format!(
        "{sign}{}{}",
        widgets::number(value, 0),
        units.unit(Quantity::Length)
    )
}

/// What the hint of an aircraft tells
fn details(plane: &Plane, units: Units) -> Hint {
    let (distance, unit) = units.distance(plane.distance);
    let mut values = vec![
        ("ICAO", plane.icao.to_uppercase()),
        (
            "Distance",
            format!("{} {unit}", widgets::number(distance, 1)),
        ),
        ("Above the drone", height(plane, units)),
    ];
    if let Some(altitude) = plane.altitude {
        values.push((
            "Altitude",
            format!(
                "{} {}",
                widgets::number(units.convert(Quantity::Length, altitude), 0),
                units.unit(Quantity::Length)
            ),
        ));
    }
    if let Some(speed) = plane.speed {
        values.push((
            "Speed",
            format!(
                "{} {}",
                widgets::number(units.convert(Quantity::Speed, speed), 0),
                units.unit(Quantity::Speed)
            ),
        ));
    }
    values.push(("Heading", format!("{:.0}°", plane.heading)));
    Hint {
        title: "Aircraft",
        values,
        detail: (plane.warning_level >= 2).then_some("The drone warns of this aircraft."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traffic(icao: &str, latitude: f64, heading: f64, speed: Option<f64>) -> Traffic {
        Traffic {
            icao: icao.into(),
            latitude,
            longitude: 0.0,
            relative_altitude: 100.0,
            altitude: None,
            heading,
            speed,
            distance: 1000.0,
            warning_level: 1,
        }
    }

    fn report(t: f64, aircraft: Vec<Traffic>) -> TrafficReport {
        TrafficReport { t, aircraft }
    }

    #[test]
    fn an_aircraft_glides_between_its_reports_the_short_way_round() {
        let reports = [
            report(0.0, vec![traffic("a", 0.0, 350.0, None)]),
            report(1.0, vec![traffic("a", 0.001, 10.0, None)]),
        ];
        let planes = at(&reports, 0.5, &|t| t * 10.0);
        assert_eq!(planes.len(), 1);
        let plane = &planes[0];
        assert!((plane.latitude - 0.0005).abs() < 1e-9);
        assert!(plane.heading < 1e-9 || (plane.heading - 360.0).abs() < 1e-9);
        // Its height above the takeoff from the drone's at each report
        assert!((plane.height - 105.0).abs() < 1e-9);
        assert!((plane.relative_altitude - 100.0).abs() < 1e-9);
    }

    #[test]
    fn after_its_last_report_an_aircraft_goes_on_then_is_gone() {
        let reports = [report(0.0, vec![traffic("a", 0.0, 0.0, Some(111.32))])];
        let planes = at(&reports, 2.0, &|_| 0.0);
        assert!((planes[0].latitude - 0.002).abs() < 1e-9);
        assert!(at(&reports, TRAFFIC_HOLD + 0.1, &|_| 0.0).is_empty());
        // Not before its first report
        let later = [report(3.0, vec![traffic("a", 0.0, 0.0, None)])];
        assert!(at(&later, 2.0, &|_| 0.0).is_empty());
    }

    #[test]
    fn a_repeated_position_is_the_last_known_the_aircraft_glides_to_the_next() {
        let reports = [
            report(0.0, vec![traffic("a", 0.0, 0.0, None)]),
            report(1.0, vec![traffic("a", 0.0, 0.0, None)]),
            report(2.0, vec![traffic("a", 0.0, 0.0, None)]),
            report(3.0, vec![traffic("a", 0.003, 0.0, None)]),
        ];
        let planes = at(&reports, 1.5, &|_| 0.0);
        assert!((planes[0].latitude - 0.0015).abs() < 1e-9);
        // Received again after a gap: from where it is then, not from before
        let later = [
            report(0.0, vec![traffic("a", 0.0, 0.0, None)]),
            report(GAP + 1.0, vec![traffic("a", 0.01, 0.0, None)]),
            report(GAP + 2.0, vec![traffic("a", 0.02, 0.0, None)]),
        ];
        let planes = at(&later, GAP + 1.5, &|_| 0.0);
        assert!((planes[0].latitude - 0.015).abs() < 1e-9);
    }

    #[test]
    fn reports_too_far_apart_are_not_joined() {
        let reports = [
            report(0.0, vec![traffic("a", 0.0, 0.0, None)]),
            report(GAP + 1.0, vec![traffic("a", 1.0, 0.0, None)]),
        ];
        let planes = at(&reports, 1.0, &|_| 0.0);
        assert_eq!(planes[0].latitude, 0.0);
    }
}
