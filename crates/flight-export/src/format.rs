//! The formats a flight exports to: what each gives, the file it makes

use flight_model::FlightLog;

/// A format a flight exports to
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Gpx,
    Kml,
    GeoJson,
    Csv,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Gpx, Format::Kml, Format::GeoJson, Format::Csv];

    /// The format's id, also the file's extension
    pub fn id(self) -> &'static str {
        match self {
            Format::Gpx => "gpx",
            Format::Kml => "kml",
            Format::GeoJson => "geojson",
            Format::Csv => "csv",
        }
    }

    pub fn from_id(id: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|format| format.id() == id)
    }

    /// The content of the file of a flight; `name` names the track in GPX and KML
    pub fn content(self, flight: &FlightLog, name: &str) -> Result<String, String> {
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).map_err(|error| error.to_string());
        match self {
            Format::Gpx => Ok(crate::gpx(flight, name)),
            Format::Kml => text(crate::kml(flight, name).map_err(|error| error.to_string())?),
            Format::GeoJson => Ok(crate::geojson(flight, crate::properties(flight)).to_string()),
            Format::Csv => text(crate::csv(flight).map_err(|error| error.to_string())?),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Format::Gpx => "GPX",
            Format::Kml => "KML",
            Format::GeoJson => "GeoJSON",
            Format::Csv => "CSV",
        }
    }

    /// What it holds, and what for
    pub fn detail(self) -> &'static str {
        match self {
            Format::Gpx => "Track with times and speed, to geotag photos",
            Format::Kml => "Track in 3D, for Google Earth",
            Format::GeoJson => "Track and summary, for maps and GIS",
            Format::Csv => "Every channel, one row per frame",
        }
    }

    /// The name of the file of a log: the log's name with the format's extension
    pub fn file_name(self, log: &str) -> String {
        let stem = log.rsplit_once('.').map_or(log, |(stem, _)| stem).trim();
        let stem = if stem.is_empty() { "flight" } else { stem };
        format!("{stem}.{}", self.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_named_after_the_log() {
        assert_eq!(
            Format::Gpx.file_name("DJIFlightRecord_2017-08-29_13-30-41.txt"),
            "DJIFlightRecord_2017-08-29_13-30-41.gpx"
        );
        assert_eq!(Format::GeoJson.file_name("log"), "log.geojson");
        assert_eq!(Format::Csv.file_name(""), "flight.csv");
    }
}
