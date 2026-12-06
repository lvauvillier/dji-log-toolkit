//! The exports of the open flight: what each gives, the file it makes

/// A format the open flight exports to
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Export {
    Gpx,
    Kml,
    GeoJson,
    Csv,
}

impl Export {
    pub const ALL: [Export; 4] = [Export::Gpx, Export::Kml, Export::GeoJson, Export::Csv];

    /// The format's id for the `flight_export` command, and the file's extension
    pub fn id(self) -> &'static str {
        match self {
            Export::Gpx => "gpx",
            Export::Kml => "kml",
            Export::GeoJson => "geojson",
            Export::Csv => "csv",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Export::Gpx => "GPX",
            Export::Kml => "KML",
            Export::GeoJson => "GeoJSON",
            Export::Csv => "CSV",
        }
    }

    /// What it holds, and what for
    pub fn detail(self) -> &'static str {
        match self {
            Export::Gpx => "Track with times and speed, to geotag photos",
            Export::Kml => "Track in 3D, for Google Earth",
            Export::GeoJson => "Track and summary, for maps and GIS",
            Export::Csv => "Every channel, one row per frame",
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
            Export::Gpx.file_name("DJIFlightRecord_2017-08-29_13-30-41.txt"),
            "DJIFlightRecord_2017-08-29_13-30-41.gpx"
        );
        assert_eq!(Export::GeoJson.file_name("log"), "log.geojson");
        assert_eq!(Export::Csv.file_name(""), "flight.csv");
    }
}
