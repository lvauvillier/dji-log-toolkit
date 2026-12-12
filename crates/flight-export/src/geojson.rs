//! The track as a GeoJSON feature: a line of the positions, with the date and time of each in
//! `coordTimes`, the convention of the GPX and KML converters

use chrono::SecondsFormat;
use flight_model::FlightLog;
use geojson::{Feature, GeoJson, Geometry, GeometryValue, JsonObject, JsonValue, Position};

/// The feature of the positions of the flight, with `properties` and the times of the positions
pub fn geojson(flight: &FlightLog, mut properties: JsonObject) -> GeoJson {
    let points = flight.track();

    let coordinates: Vec<Position> = points
        .iter()
        .map(|point| {
            Position::from([
                point.longitude,
                point.latitude,
                point.altitude.unwrap_or(0.0),
            ])
        })
        .collect();
    // A line has two positions at least
    let geometry =
        (coordinates.len() >= 2).then(|| Geometry::new(GeometryValue::LineString { coordinates }));

    let coord_times: Option<Vec<JsonValue>> = points
        .iter()
        .map(|point| {
            flight
                .timeline
                .date_time(point.t)
                .map(|time| time.to_rfc3339_opts(SecondsFormat::Millis, true).into())
        })
        .collect();
    if let Some(coord_times) = coord_times.filter(|times| !times.is_empty()) {
        properties.insert("coordTimes".to_owned(), JsonValue::Array(coord_times));
    }

    GeoJson::Feature(Feature {
        bbox: None,
        geometry,
        id: None,
        properties: Some(properties),
        foreign_members: None,
    })
}

/// The serial numbers of [`properties`] left out, as a log without them: null
pub fn leave_out_serials(properties: &mut JsonObject) {
    for key in ["aircraftSN", "cameraSN"] {
        if let Some(value) = properties.get_mut(key) {
            *value = JsonValue::Null;
        }
    }
}

/// What the model knows of the flight, in the property names of the DJI logs' details where they
/// have one: the aircraft, the place, the start, the duration and the maximums. A value the log
/// leaves out is null.
pub fn properties(flight: &FlightLog) -> JsonObject {
    let meta = &flight.meta;
    let summary = &flight.summary;
    let text = |value: &Option<String>| value.clone().map_or(JsonValue::Null, JsonValue::from);
    let number = |value: Option<f64>| value.map_or(JsonValue::Null, number);
    [
        ("aircraftName", text(&meta.aircraft.name)),
        ("aircraftModel", text(&meta.aircraft.model)),
        ("aircraftSN", text(&meta.aircraft.serial)),
        ("cameraSN", text(&meta.camera_serial)),
        ("location", text(&meta.location)),
        (
            "startTime",
            summary
                .start
                .map(|t| t.to_rfc3339_opts(SecondsFormat::Millis, true))
                .into(),
        ),
        ("totalTime", number(Some(summary.duration))),
        ("airTime", number(summary.air_time)),
        ("totalDistance", number(summary.distance_traveled)),
        ("maxDistanceToHome", number(summary.max_distance_to_home)),
        ("maxHeight", number(summary.max_height)),
        ("maxHorizontalSpeed", number(summary.max_horizontal_speed)),
        ("maxAscentSpeed", number(summary.max_ascent_speed)),
        ("maxDescentSpeed", number(summary.max_descent_speed)),
        ("captureNum", summary.photos.into()),
        ("videoNum", summary.videos.into()),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect()
}

/// A JSON number, null when it isn't finite
pub(crate) fn number(value: f64) -> JsonValue {
    serde_json::Number::from_f64(value)
        .map(JsonValue::Number)
        .unwrap_or(JsonValue::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::flight;

    #[test]
    fn line_of_the_positions_with_their_times() {
        let flight = flight(
            &[
                (0.0, 0.0, 0.0),
                (48.8566, 2.3522, 0.1),
                (48.8567, 2.3524, 0.2),
            ],
            Some("2024-09-08T12:54:46.050Z"),
        );

        let GeoJson::Feature(feature) = geojson(&flight, properties(&flight)) else {
            panic!("not a feature");
        };

        let Some(GeometryValue::LineString { coordinates }) =
            feature.geometry.map(|geometry| geometry.value)
        else {
            panic!("not a line");
        };
        // The frame without position is left out
        assert_eq!(coordinates.len(), 2);
        assert_eq!(coordinates[0], Position::from([2.3522, 48.8566, 152.25]));

        let properties = feature.properties.unwrap();
        assert_eq!(properties["startTime"], "2024-09-08T12:54:46.050Z");
        assert_eq!(
            properties["coordTimes"],
            serde_json::json!(["2024-09-08T12:54:46.150Z", "2024-09-08T12:54:46.250Z"])
        );
    }

    #[test]
    fn no_line_without_two_positions() {
        let flight = flight(&[(0.0, 0.0, 0.0)], None);
        let GeoJson::Feature(feature) = geojson(&flight, properties(&flight)) else {
            panic!("not a feature");
        };
        assert!(feature.geometry.is_none());
        let properties = feature.properties.unwrap();
        assert!(properties["startTime"].is_null());
        assert!(!properties.contains_key("coordTimes"));
    }

    #[test]
    fn serials_left_out_are_null() {
        let mut flight = flight(&[(0.0, 0.0, 0.0)], None);
        flight.meta.aircraft.serial = Some("08QUE5D00A1B7B".into());
        flight.meta.camera_serial = Some("12345".into());
        let mut properties = properties(&flight);
        assert_eq!(properties["aircraftSN"], "08QUE5D00A1B7B");
        leave_out_serials(&mut properties);
        assert!(properties["aircraftSN"].is_null());
        assert!(properties["cameraSN"].is_null());
        assert!(properties.contains_key("aircraftName"));
    }
}
