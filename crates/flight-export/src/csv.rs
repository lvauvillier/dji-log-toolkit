//! Every channel of the flight in CSV, one row per frame: the time, then the sampled channels in
//! the units of the model (meters, meters per second, degrees, volts…), then the states as their
//! labels. A value the frame doesn't have is an empty field.

use flight_model::{Channel, FlightLog, Quantity};

/// The CSV of the flight's channels
pub fn csv(flight: &FlightLog) -> Result<Vec<u8>, csv::Error> {
    csv_of(flight, None)
}

/// The CSV of some of the flight's channels, in their order, those it has; all of them with none
pub fn csv_of(flight: &FlightLog, channels: Option<&[Channel]>) -> Result<Vec<u8>, csv::Error> {
    let columns: Vec<Channel> = match channels {
        Some(channels) => channels
            .iter()
            .copied()
            .filter(|&channel| flight.has(channel))
            .collect(),
        None => flight
            .series
            .iter()
            .filter(|(_, series)| series.has_values())
            .map(|(channel, _)| *channel)
            .chain(flight.states.keys().copied())
            .collect(),
    };
    let dated = flight.timeline.start.is_some();

    let mut writer = csv::Writer::from_writer(Vec::new());
    let mut header = vec!["time_s".to_owned()];
    if dated {
        header.push("date_time".to_owned());
    }
    header.extend(columns.iter().map(|&channel| {
        if flight.states(channel).is_some() {
            channel.id()
        } else {
            column(channel)
        }
    }));
    writer.write_record(&header)?;

    let mut row = Vec::with_capacity(header.len());
    for (frame, &t) in flight.timeline.t.iter().enumerate() {
        row.clear();
        row.push(format!("{t:.3}"));
        if dated {
            row.push(
                flight
                    .timeline
                    .date_time(t)
                    .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
                    .unwrap_or_default(),
            );
        }
        row.extend(columns.iter().map(|&channel| {
            if let Some(states) = flight.states(channel) {
                return states
                    .at_frame(frame)
                    .map(|value| value.label.clone())
                    .unwrap_or_default();
            }
            let value = flight.series(channel).map_or(f64::NAN, |s| s.get(frame));
            if value.is_finite() {
                value.to_string()
            } else {
                String::new()
            }
        }));
        writer.write_record(&row)?;
    }
    writer
        .into_inner()
        .map_err(|error| error.into_error().into())
}

/// The name of a sampled channel's column: its id, then its unit in words
fn column(channel: Channel) -> String {
    let unit = match channel.info().quantity {
        Quantity::Coordinate | Quantity::Angle => "deg",
        Quantity::Length => "m",
        Quantity::Speed => "m_s",
        Quantity::Voltage => "v",
        Quantity::Current => "a",
        Quantity::Temperature => "c",
        Quantity::Charge => "mah",
        Quantity::Power => "w",
        Quantity::Energy => "wh",
        Quantity::Duration => "s",
        Quantity::Percent => "percent",
        Quantity::Count | Quantity::State => "",
    };
    let id = channel.id();
    if unit.is_empty() {
        id
    } else {
        format!("{id}_{unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::flight;

    #[test]
    fn one_row_per_frame_with_units_in_the_header() {
        let flight = flight(
            &[(0.0, 0.0, 0.0), (48.8566, 2.3522, 0.1)],
            Some("2024-09-08T12:54:46.050Z"),
        );
        let csv = String::from_utf8(csv(&flight).unwrap()).unwrap();
        let mut lines = csv.lines();
        let header: Vec<&str> = lines.next().unwrap().split(',').collect();
        assert_eq!(&header[..2], ["time_s", "date_time"]);
        assert!(header.contains(&"latitude_deg"));
        assert!(header.contains(&"altitude_m"));
        let latitude = header.iter().position(|h| *h == "latitude_deg").unwrap();
        let rows: Vec<Vec<&str>> = lines.map(|line| line.split(',').collect()).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][latitude], "");
        assert_eq!(rows[1][latitude], "48.8566");
        assert_eq!(rows[1][1], "2024-09-08T12:54:46.150Z");
    }

    #[test]
    fn no_date_column_without_a_date() {
        let csv = String::from_utf8(csv(&flight(&[(1.0, 2.0, 0.0)], None)).unwrap()).unwrap();
        assert!(!csv.lines().next().unwrap().contains("date_time"));
    }
}
