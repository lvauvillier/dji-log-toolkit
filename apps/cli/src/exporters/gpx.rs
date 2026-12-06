use flight_model::FlightLog;
use std::path::Path;

use dji_log_parser::frame::Frame;
use dji_log_parser::record::Record;
use dji_log_parser::DJILog;

use crate::{write_file, Cli, ExportResult, Exporter};

/// Track of the aircraft in GPX 1.1, with the date and time of each point, and its speed in the
/// Garmin extension: read by the photo geotagging, video overlay and mapping tools
pub struct GpxExporter;

impl Exporter for GpxExporter {
    fn export(
        &self,
        _parser: &DJILog,
        _records: &[Record],
        _frames: &[Frame],
        flight: &FlightLog,
        args: &Cli,
    ) -> ExportResult {
        if let Some(gpx_path) = &args.gpx {
            let name = Path::new(&args.filepath)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            write_file(gpx_path, flight_export::gpx(flight, &name).as_bytes())?;
        }
        Ok(())
    }
}
