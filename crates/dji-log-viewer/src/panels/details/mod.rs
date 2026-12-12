//! Everything the log tells about the flight: its main figures as tiles, then where it was, the
//! aircraft, its batteries and the app, in sections of rows of a name and a value, each under its
//! icon. A value the log leaves out has no row.

use std::sync::Arc;

use egui::{vec2, Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use flight_model::{BatteryChannel, BatteryId, BatteryInfo, Channel, FlightLog, Quantity, Series};

use crate::theme;
use crate::timeline::clock;
use crate::ui::icons::{self, Icon};
use crate::ui::widgets;
use crate::units::Units;

mod visuals;

use visuals::{Charge, Visual};

const ROW_HEIGHT: f32 = 24.0;
const TILE_HEIGHT: f32 = 52.0;
/// The tiles three side by side as the panel's width holds them, then two, then one
const TILE_COLUMNS: usize = 3;
/// The narrowest a tile is before the grid takes a column less
const TILE_MIN_WIDTH: f32 = 140.0;
/// The scroll bar's width and its gap to the values
const SCROLL_BAR: f32 = 10.0;

/// What the panel shows of a flight
struct Content {
    tiles: Vec<(&'static str, String)>,
    sections: Vec<Section>,
}

/// A group of rows under a heading
struct Section {
    icon: Icon,
    title: String,
    /// Drawings above the rows
    visuals: Vec<Visual>,
    /// A name, a value, and the value's color when not the ink's
    rows: Vec<(&'static str, String, Option<Color32>)>,
}

/// The warnings of a log that doesn't give them, in percent: the low and the critical one
const DEFAULT_WARNINGS: [f64; 2] = [20.0, 10.0];

/// A serial number as shown: when hidden, its first four and last two characters only, enough
/// to tell two apart without giving it away
fn shown_serial(serial: Option<&str>, hidden: bool) -> Option<String> {
    let serial = serial?;
    if !hidden {
        return Some(serial.to_owned());
    }
    let chars: Vec<char> = serial.chars().collect();
    let kept = if chars.len() > 8 { (4, 2) } else { (0, 0) };
    let hidden = chars.len() - kept.0 - kept.1;
    Some(
        chars[..kept.0]
            .iter()
            .chain(std::iter::repeat_n(&'•', hidden))
            .chain(&chars[chars.len() - kept.1..])
            .collect(),
    )
}

#[profiling::function]
pub fn ui(ui: &mut Ui, flight: &FlightLog, units: Units, hide_serials: bool) {
    // The same through the flight: worked out once, from its whole series, for its units
    // and the colors of the theme
    let id = egui::Id::unique((
        "details",
        std::ptr::from_ref(flight) as usize,
        flight.series.len(),
        std::mem::discriminant(&units),
        ui.visuals().dark_mode,
        hide_serials,
    ));
    let content = ui
        .data(|d| d.get_temp::<Arc<Content>>(id))
        .unwrap_or_else(|| {
            let content = Arc::new(Content {
                tiles: tiles(flight, units),
                sections: sections(flight, units, hide_serials)
                    .into_iter()
                    .filter(|s| !s.rows.is_empty() || !s.visuals.is_empty())
                    .collect(),
            });
            ui.data_mut(|d| d.insert_temp(id, content.clone()));
            content
        });
    let (tiles, sections) = (&content.tiles, &content.sections);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            // Room on the right for the scroll bar, which floats over the content
            let width = ui.available_width() - SCROLL_BAR;
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            if !tiles.is_empty() {
                tile_grid(ui, tiles);
                ui.add_space(18.0);
            }
            for (index, section) in sections.iter().enumerate() {
                if index > 0 {
                    ui.add_space(18.0);
                }
                heading(ui, section.icon, &section.title);
                ui.add_space(6.0);
                for visual in &section.visuals {
                    visual.ui(ui);
                    ui.add_space(8.0);
                }
                for (name, value, color) in &section.rows {
                    row(ui, name, value, color.unwrap_or(theme::ink()));
                }
            }
        });
}

/// The main figures of the flight, a name above a value
fn tiles(flight: &FlightLog, units: Units) -> Vec<(&'static str, String)> {
    let summary = &flight.summary;
    let measure = |quantity: Quantity, precision: usize| {
        move |v: f64| {
            format!(
                "{} {}",
                widgets::number(units.convert(quantity, v), precision),
                units.unit(quantity)
            )
        }
    };
    let distance = |m: f64| {
        let (value, unit) = units.distance(m);
        format!("{} {unit}", widgets::number(value, 2))
    };
    let max_altitude = flight
        .series
        .get(&Channel::AltitudeMsl)
        .and_then(|s| fold(s, f64::max));
    [
        ("Duration", Some(clock(summary.duration))),
        ("Distance flown", summary.distance_traveled.map(distance)),
        (
            "Max speed",
            summary
                .max_horizontal_speed
                .map(measure(Quantity::Speed, 1)),
        ),
        (
            "Max height",
            summary.max_height.map(measure(Quantity::Length, 0)),
        ),
        (
            "Max altitude",
            max_altitude.map(measure(Quantity::Length, 0)),
        ),
        (
            "Max from home",
            summary
                .max_distance_to_home
                .map(measure(Quantity::Length, 0)),
        ),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)))
    .collect()
}

/// The tiles in a grid of thin lines, in a rounded frame
fn tile_grid(ui: &mut Ui, tiles: &[(&'static str, String)]) {
    let width = ui.available_width();
    let columns = ((width / TILE_MIN_WIDTH) as usize).clamp(1, TILE_COLUMNS);
    let rows = tiles.len().div_ceil(columns);
    let (rect, _) = ui.allocate_exact_size(vec2(width, TILE_HEIGHT * rows as f32), Sense::hover());
    let painter = ui.painter();
    let stroke = Stroke::new(1.0, theme::line());
    painter.rect(
        rect.shrink(0.5),
        CornerRadius::same(6),
        crate::panels::bar_color(),
        stroke,
        StrokeKind::Inside,
    );
    let cell = vec2(width / columns as f32, TILE_HEIGHT);
    for row in 1..rows {
        let y = rect.top() + cell.y * row as f32;
        painter.hline(rect.x_range(), y, stroke);
    }
    for column in 1..columns {
        let x = rect.left() + cell.x * column as f32;
        painter.vline(x, rect.y_range(), stroke);
    }
    for (index, (name, value)) in tiles.iter().enumerate() {
        let at = Pos2::new(
            rect.left() + cell.x * (index % columns) as f32,
            rect.top() + cell.y * (index / columns) as f32,
        );
        let tile = Rect::from_min_size(at, cell);
        let label = painter.layout_job(widgets::caps(name, theme::mono(9.5), theme::ink_3()));
        painter.galley(
            Pos2::new(tile.center().x - label.size().x / 2.0, tile.top() + 10.0),
            label,
            theme::ink_3(),
        );
        painter.text(
            Pos2::new(tile.center().x, tile.bottom() - 10.0),
            Align2::CENTER_BOTTOM,
            value,
            theme::mono(15.0),
            theme::ink(),
        );
        let spoken = format!("{name}: {value}");
        let response = ui.interact(tile, ui.scope_id().with(("tile", index)), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &spoken));
    }
}

/// A section's icon and its name in capitals
fn heading(ui: &mut Ui, icon: Icon, title: &str) {
    const ICON: f32 = 14.0;
    let job = widgets::caps(title, theme::mono(11.0), theme::ink_3());
    let galley = ui.painter().layout_job(job);
    let size = vec2(ICON + 8.0 + galley.size().x, ICON.max(galley.size().y));
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, title));
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + ICON / 2.0, rect.center().y),
        Vec2::splat(ICON),
    );
    icons::paint(ui.painter(), icon_rect, icon, theme::ink_3());
    ui.painter().galley(
        Pos2::new(
            icon_rect.right() + 8.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        theme::ink_3(),
    );
}

/// A name on the left, its value on the right, a line below; the value under the name, on the
/// right, when the two don't fit side by side
fn row(ui: &mut Ui, name: &str, value: &str, color: Color32) {
    const GAP: f32 = 12.0;
    let width = ui.available_width();
    let name = ui
        .painter()
        .layout_no_wrap(name.to_owned(), theme::body(12.5), theme::ink_3());
    let value = ui
        .painter()
        .layout_no_wrap(value.to_owned(), theme::mono(12.0), color);
    let fits = name.size().x + GAP + value.size().x <= width;
    let height = if fits { ROW_HEIGHT } else { ROW_HEIGHT * 1.7 };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let spoken = format!("{}: {}", name.text(), value.text());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &spoken));
    let painter = ui.painter();
    let (name_y, value_y) = if fits {
        (rect.center().y, rect.center().y)
    } else {
        (
            rect.top() + ROW_HEIGHT * 0.5,
            rect.bottom() - ROW_HEIGHT * 0.45,
        )
    };
    let (name_size, value_size) = (name.size(), value.size());
    painter.galley(
        Pos2::new(rect.left(), name_y - name_size.y / 2.0),
        name,
        theme::ink_3(),
    );
    painter.galley(
        Pos2::new(rect.right() - value_size.x, value_y - value_size.y / 2.0),
        value,
        color,
    );
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, theme::line()),
    );
}

fn sections(flight: &FlightLog, units: Units, hide_serials: bool) -> Vec<Section> {
    let serial = |serial: &Option<String>| shown_serial(serial.as_deref(), hide_serials);
    let summary = &flight.summary;
    let meta = &flight.meta;
    let length = |m: f64| {
        format!(
            "{} {}",
            widgets::number(units.convert(Quantity::Length, m), 0),
            units.unit(Quantity::Length)
        )
    };
    let speed = |v: f64| {
        format!(
            "{} {}",
            widgets::number(units.convert(Quantity::Speed, v), 1),
            units.unit(Quantity::Speed)
        )
    };
    let position = |[lat, lon]: [f64; 2]| format!("{lat:.5}, {lon:.5}");
    let count = |n: u32| n.to_string();
    // A setting or a count over the flight: one value, or from the lowest to the highest
    let span = |[low, high]: [f64; 2], show: &dyn Fn(f64) -> String| {
        if (high - low).abs() < 0.5 {
            show(low)
        } else {
            format!("{} to {}", show(low), show(high))
        }
    };

    // The figures of the tiles are not repeated here
    let flight_rows = [
        (
            "Start",
            summary
                .start
                .map(|t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string()),
        ),
        ("Air time", summary.air_time.map(clock)),
        ("Takeoffs", summary.takeoffs.map(count)),
        ("Location", meta.location.clone()),
        ("Max ascent speed", summary.max_ascent_speed.map(speed)),
        ("Max descent speed", summary.max_descent_speed.map(speed)),
        (
            "Photos",
            (summary.photos > 0).then(|| count(summary.photos)),
        ),
        (
            "Videos",
            (summary.videos > 0).then(|| count(summary.videos)),
        ),
        ("Warnings", Some(count(summary.warnings))),
    ];
    let position_rows = [
        ("Takeoff", summary.takeoff_position.map(position)),
        ("Home", summary.home_position.map(position)),
        ("Home at the end", summary.last_home_position.map(position)),
        (
            "Return home height",
            summary.return_home_height.map(|h| span(h, &length)),
        ),
        (
            "Height limit",
            summary.height_limit.map(|h| span(h, &length)),
        ),
        (
            "Satellites",
            summary.satellites.map(|n| span(n, &|n| format!("{n:.0}"))),
        ),
    ];
    let aircraft_rows = [
        ("Name", meta.aircraft.name.clone()),
        ("Model", meta.aircraft.model.clone()),
        ("Serial", serial(&meta.aircraft.serial)),
        ("Camera serial", serial(&meta.camera_serial)),
        ("Remote serial", serial(&meta.remote_serial)),
    ];
    let mut flight_section = section(Icon::Info, "Flight", flight_rows);
    flight_section
        .visuals
        .extend(visuals::modes(flight).map(Visual::Modes));
    let mut sections = vec![
        flight_section,
        section(Icon::Navigation, "Position", position_rows),
        section(Icon::Aircraft, "Aircraft", aircraft_rows),
    ];

    // One section per battery, the first with the totals of the flight where its pack has none
    let several = meta.batteries.len() > 1;
    for (index, battery) in meta.batteries.iter().enumerate() {
        let title = match (several, battery.id) {
            (true, BatteryId::Pack(pack)) => format!("Battery {pack}"),
            _ => "Battery".to_owned(),
        };
        sections.push(battery_section(
            flight,
            &title,
            Some(battery),
            index == 0,
            units,
            hide_serials,
        ));
    }
    if meta.batteries.is_empty() {
        sections.push(battery_section(
            flight,
            "Battery",
            None,
            true,
            units,
            hide_serials,
        ));
    }

    let app = meta.app.as_ref();
    sections.push(section(
        Icon::List,
        "Log",
        [
            ("App", app.map(|a| a.name.clone())),
            ("App version", app.and_then(|a| a.version.clone())),
            ("Format", Some(meta.source.format.clone())),
            ("Format version", meta.source.format_version.clone()),
        ],
    ));
    sections
}

/// A battery's charge as a bar, then what it went through during the flight and what it is
fn battery_section(
    flight: &FlightLog,
    title: &str,
    battery: Option<&BatteryInfo>,
    first: bool,
    units: Units,
    hide_serials: bool,
) -> Section {
    let id = battery.map_or(BatteryId::Total, |b| b.id);
    // A channel of the battery, or the total's for the first when the pack has none
    let series = |channel: BatteryChannel| {
        let own = flight.series.get(&Channel::Battery(id, channel));
        own.or_else(|| {
            first
                .then(|| {
                    flight
                        .series
                        .get(&Channel::Battery(BatteryId::Total, channel))
                })
                .flatten()
        })
    };
    let ends = |channel| series(channel).and_then(ends);
    let range = |channel| {
        let series = series(channel)?;
        Some([fold(series, f64::min)?, fold(series, f64::max)?])
    };
    let most = |channel| series(channel).and_then(|s| fold(s, f64::max));

    let charge = ends(BatteryChannel::ChargeLevel).map(|[start, end]| {
        let warning = |channel, default| {
            ends(channel)
                .map(|[_, last]| last)
                .filter(|w| *w > 0.0)
                .unwrap_or(default)
        };
        let [low, critical] = DEFAULT_WARNINGS;
        let color = if end <= warning(BatteryChannel::CriticalWarning, critical) {
            theme::error()
        } else if end <= warning(BatteryChannel::LowWarning, low) {
            theme::warning()
        } else {
            theme::success()
        };
        Charge { start, end, color }
    });
    let consumed = ends(BatteryChannel::RemainingCapacity)
        .map(|[start, end]| start - end)
        .filter(|used| *used > 0.0);
    let lowest_cell = flight
        .series
        .iter()
        .filter(|(channel, _)| {
            matches!(channel, Channel::Battery(b, BatteryChannel::CellVoltage(_)) if *b == id)
        })
        .filter_map(|(_, series)| fold(series, f64::min))
        .reduce(f64::min)
        .or_else(|| first.then_some(flight.summary.lowest_cell_voltage).flatten());
    let temperature = |c: f64| {
        format!(
            "{}{}",
            widgets::number(units.convert(Quantity::Temperature, c), 0),
            units.unit(Quantity::Temperature)
        )
    };
    let between = |[low, high]: [f64; 2], show: &dyn Fn(f64) -> String| {
        format!("{} – {}", show(low), show(high))
    };
    let volts = |v: f64| format!("{v:.2} V");

    let mut section = section(
        Icon::Battery,
        title,
        [
            ("Consumed", consumed.map(|mah| format!("{mah:.0} mAh"))),
            (
                "Voltage",
                range(BatteryChannel::Voltage).map(|[low, high]| format!("{low:.2} – {high:.2} V")),
            ),
            ("Lowest cell", lowest_cell.map(volts)),
            (
                "Cell deviation",
                most(BatteryChannel::CellDeviation).map(|v| format!("{v:.3} V")),
            ),
            (
                "Temperature",
                range(BatteryChannel::Temperature).map(|t| between(t, &temperature)),
            ),
            (
                "Peak draw",
                most(BatteryChannel::Current)
                    .filter(|a| *a > 0.0)
                    .map(|a| format!("{a:.1} A")),
            ),
            (
                "Charge cycles",
                battery.and_then(|b| b.cycle_count).map(|n| n.to_string()),
            ),
            (
                "Full capacity",
                battery
                    .and_then(|b| b.full_capacity)
                    .map(|c| format!("{c} mAh")),
            ),
            (
                "Cells",
                battery.and_then(|b| b.cell_count).map(|n| n.to_string()),
            ),
            (
                "Serial",
                battery.and_then(|b| shown_serial(b.serial.as_deref(), hide_serials)),
            ),
        ],
    );
    // The charge first, in the color of what is left
    if let Some(charge) = charge {
        let value = format!("{:.0}% → {:.0}%", charge.start, charge.end);
        section
            .rows
            .insert(0, ("Charge", value, Some(charge.color)));
    }
    section.visuals.extend(charge.map(Visual::Charge));
    section
}

/// The first and the last values that aren't missing
fn ends(series: &Series) -> Option<[f64; 2]> {
    let mut values = series.iter().filter(|v| !v.is_nan());
    let first = values.next()?;
    Some([first, values.last().unwrap_or(first)])
}

/// Folds the values that aren't missing
fn fold(series: &Series, f: fn(f64, f64) -> f64) -> Option<f64> {
    series.iter().filter(|v| !v.is_nan()).reduce(f)
}

/// A section of the rows that have a value
fn section<const N: usize>(
    icon: Icon,
    title: &str,
    rows: [(&'static str, Option<String>); N],
) -> Section {
    Section {
        icon,
        title: title.to_owned(),
        visuals: Vec::new(),
        rows: rows
            .into_iter()
            // Nothing but separators, as a location without its parts, is no value
            .filter_map(|(name, value)| {
                let value = value.filter(|v| v.chars().any(char::is_alphanumeric))?;
                Some((name, value, None))
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_serial_keeps_only_its_ends() {
        assert_eq!(
            shown_serial(Some("08QUE5D00A1B7B"), true).as_deref(),
            Some("08QU••••••••7B")
        );
        // Too short to keep any of it
        assert_eq!(
            shown_serial(Some("ABC123"), true).as_deref(),
            Some("••••••")
        );
        assert_eq!(
            shown_serial(Some("08QUE5D00A1B7B"), false).as_deref(),
            Some("08QUE5D00A1B7B")
        );
        assert_eq!(shown_serial(None, true), None);
    }
}
