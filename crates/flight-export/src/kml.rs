//! The track in KML 2.2, at its altitudes above sea level, named after the aircraft

use std::collections::HashMap;

use flight_model::FlightLog;
use kml::types::{AltitudeMode, Coord, Geometry, LineString, Placemark};
use kml::{Kml, KmlDocument, KmlVersion, KmlWriter};

/// The KML document of the positions of the flight, as one placemark named `name`
pub fn kml(flight: &FlightLog, name: &str) -> Result<Vec<u8>, kml::Error> {
    let coords = flight
        .track()
        .iter()
        .map(|point| Coord {
            x: point.longitude,
            y: point.latitude,
            z: Some(point.altitude.unwrap_or(0.0)),
        })
        .collect();

    let attrs = [
        ("xmlns", "http://www.opengis.net/kml/2.2"),
        ("xmlns:gx", "http://www.google.com/kml/ext/2.2"),
        ("xmlns:kml", "http://www.opengis.net/kml/2.2"),
        ("xmlns:atom", "http://www.w3.org/2005/Atom"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect::<HashMap<_, _>>();

    let document = KmlDocument::<f64> {
        version: KmlVersion::V22,
        attrs,
        elements: vec![Kml::Placemark(Placemark {
            name: Some(name.to_owned()),
            geometry: Some(Geometry::LineString(LineString {
                coords,
                altitude_mode: AltitudeMode::Absolute,
                ..LineString::default()
            })),
            ..Placemark::default()
        })],
    };

    let mut buf = Vec::new();
    KmlWriter::from_writer(&mut buf).write(&Kml::KmlDocument(document))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::flight;

    #[test]
    fn a_line_of_the_positions_named_after_the_aircraft() {
        let flight = flight(&[(0.0, 0.0, 0.0), (48.8566, 2.3522, 0.1)], None);
        let kml = String::from_utf8(kml(&flight, "df005").unwrap()).unwrap();
        assert!(kml.contains("<name>df005</name>"));
        assert!(kml.contains("2.3522,48.8566,152.25"));
        assert!(kml.contains("<altitudeMode>absolute</altitudeMode>"));
    }
}
