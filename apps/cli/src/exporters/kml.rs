use dji_log_parser::frame::Frame;
use dji_log_parser::record::Record;
use dji_log_parser::DJILog;
use flight_model::FlightLog;

use crate::{write_file, Cli, ExportResult, Exporter};

pub struct KmlExporter;

impl Exporter for KmlExporter {
    fn export(
        &self,
        parser: &DJILog,
        _records: &[Record],
        _frames: &[Frame],
        flight: &FlightLog,
        args: &Cli,
    ) -> ExportResult {
        if let Some(kml_path) = &args.kml {
            let kml = flight_export::kml(flight, &parser.details.aircraft_name)?;
            write_file(kml_path, &kml)?;
        }
        Ok(())
    }
}
