//! Everything the log tells about the flight, the aircraft, its batteries and the app, as rows of
//! a name and a value. A value the log leaves out has no row.

use egui::{Align2, Sense, Stroke, Ui, Vec2};
use flight_model::{BatteryId, FlightLog, Quantity};

use crate::theme;
use crate::timeline::clock;
use crate::ui::widgets;
use crate::units::Units;

const ROW_HEIGHT: f32 = 24.0;

/// A group of rows under a heading
struct Section {
    title: String,
    rows: Vec<(&'static str, String)>,
}

pub fn ui(ui: &mut Ui, flight: &FlightLog, units: Units) {
    let sections: Vec<Section> = sections(flight, units)
        .into_iter()
        .filter(|s| !s.rows.is_empty())
        .collect();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, section) in sections.iter().enumerate() {
                if index > 0 {
                    ui.add_space(16.0);
                }
                widgets::section_label(ui, &section.title);
                ui.add_space(4.0);
                for (name, value) in &section.rows {
                    row(ui, name, value);
                }
            }
        });
}

/// A name on the left, its value on the right, a line below
fn row(ui: &mut Ui, name: &str, value: &str) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::hover());
    let spoken = format!("{name}: {value}");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &spoken));
    let painter = ui.painter();
    painter.text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        name,
        theme::body(12.5),
        theme::ink_3(),
    );
    painter.text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        value,
        theme::mono(12.0),
        theme::ink(),
    );
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, theme::line()),
    );
}

fn sections(flight: &FlightLog, units: Units) -> Vec<Section> {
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
    let distance = |m: f64| {
        let (value, unit) = units.distance(m);
        format!("{} {unit}", widgets::number(value, 2))
    };
    let position = |[lat, lon]: [f64; 2]| format!("{lat:.5}, {lon:.5}");
    let count = |n: u32| n.to_string();

    let flight_rows = [
        (
            "Start",
            summary
                .start
                .map(|t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string()),
        ),
        ("Duration", Some(clock(summary.duration))),
        ("Air time", summary.air_time.map(clock)),
        ("Takeoffs", summary.takeoffs.map(count)),
        ("Location", meta.location.clone()),
        ("Takeoff", summary.takeoff_position.map(position)),
        ("Distance flown", summary.distance_traveled.map(distance)),
        (
            "Max distance from home",
            summary.max_distance_to_home.map(length),
        ),
        ("Max height", summary.max_height.map(length)),
        ("Max speed", summary.max_horizontal_speed.map(speed)),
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
    let aircraft_rows = [
        ("Name", meta.aircraft.name.clone()),
        ("Model", meta.aircraft.model.clone()),
        ("Serial", meta.aircraft.serial.clone()),
        ("Camera serial", meta.camera_serial.clone()),
        ("Remote serial", meta.remote_serial.clone()),
    ];
    let mut sections = vec![
        section("Flight", flight_rows),
        section("Aircraft", aircraft_rows),
    ];

    // One section per battery, the totals of the flight in the first
    let several = meta.batteries.len() > 1;
    for (index, battery) in meta.batteries.iter().enumerate() {
        let title = match (several, battery.id) {
            (true, BatteryId::Pack(pack)) => format!("Battery {pack}"),
            _ => "Battery".to_owned(),
        };
        let first = index == 0;
        let rows = [
            ("Serial", battery.serial.clone()),
            ("Cells", battery.cell_count.map(|n| n.to_string())),
            ("Charge cycles", battery.cycle_count.map(count)),
            (
                "Full capacity",
                battery.full_capacity.map(|c| format!("{c} mAh")),
            ),
            (
                "Charge used",
                summary
                    .charge_used
                    .filter(|_| first)
                    .map(|c| format!("{c:.0} %")),
            ),
            (
                "Lowest cell",
                summary
                    .lowest_cell_voltage
                    .filter(|_| first)
                    .map(|v| format!("{v:.2} V")),
            ),
        ];
        sections.push(section(&title, rows));
    }
    if meta.batteries.is_empty() {
        sections.push(section(
            "Battery",
            [
                (
                    "Charge used",
                    summary.charge_used.map(|c| format!("{c:.0} %")),
                ),
                (
                    "Lowest cell",
                    summary.lowest_cell_voltage.map(|v| format!("{v:.2} V")),
                ),
            ],
        ));
    }

    let app = meta.app.as_ref();
    sections.push(section(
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

/// A section of the rows that have a value
fn section<const N: usize>(title: &str, rows: [(&'static str, Option<String>); N]) -> Section {
    Section {
        title: title.to_owned(),
        rows: rows
            .into_iter()
            .filter_map(|(name, value)| Some((name, value.filter(|v| !v.is_empty())?)))
            .collect(),
    }
}
