//! The manned aircraft around the drone, as its ADS-B receiver reported them: a report every
//! second or so, each with all the aircraft received then. Kept as reported: where an aircraft
//! is between two reports is for whoever draws it to work out.

use serde::Serialize;

/// The aircraft received at a time
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrafficReport {
    /// Seconds since the first frame
    pub t: f64,
    pub aircraft: Vec<Traffic>,
}

/// An aircraft of a report
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Traffic {
    /// Its ICAO address, 6 hexadecimal characters: the same aircraft from report to report
    pub icao: String,
    /// Degrees
    pub latitude: f64,
    /// Degrees
    pub longitude: f64,
    /// Meters above the drone, negative under it
    pub relative_altitude: f64,
    /// Meters above sea level, when the drone reports it
    pub altitude: Option<f64>,
    /// Degrees clockwise from north
    pub heading: f64,
    /// Meters per second over the ground, when the drone reports it
    pub speed: Option<f64>,
    /// Meters from the drone, horizontally
    pub distance: f64,
    /// 0 to 4, 1 when there is no particular risk
    pub warning_level: u8,
}

/// How long a report still tells the aircraft around, in seconds: the reports come every second
/// or so, and an aircraft no longer received is left out of the next one
pub const TRAFFIC_HOLD: f64 = 5.0;

/// The last report at or before `t`, while it holds
pub(crate) fn report_at(reports: &[TrafficReport], t: f64) -> Option<&TrafficReport> {
    let index = reports.partition_point(|r| r.t <= t).checked_sub(1)?;
    let report = &reports[index];
    (t - report.t <= TRAFFIC_HOLD).then_some(report)
}

/// The count of aircraft at each time, from the last report while it holds; none without any
pub(crate) fn counts(reports: &[TrafficReport], t: &[f64]) -> Option<Vec<f32>> {
    if reports.is_empty() {
        return None;
    }
    Some(
        t.iter()
            .map(|&t| report_at(reports, t).map_or(0.0, |r| r.aircraft.len() as f32))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(t: f64, count: usize) -> TrafficReport {
        let traffic = Traffic {
            icao: "abc123".into(),
            latitude: 0.0,
            longitude: 0.0,
            relative_altitude: 0.0,
            altitude: None,
            heading: 0.0,
            speed: None,
            distance: 0.0,
            warning_level: 1,
        };
        TrafficReport {
            t,
            aircraft: vec![traffic; count],
        }
    }

    #[test]
    fn a_report_holds_a_few_seconds() {
        let reports = [report(1.0, 2), report(2.0, 3)];
        assert!(report_at(&reports, 0.5).is_none());
        assert_eq!(report_at(&reports, 1.5).unwrap().t, 1.0);
        assert_eq!(report_at(&reports, 6.9).unwrap().t, 2.0);
        assert!(report_at(&reports, 7.1).is_none());
        assert_eq!(
            counts(&reports, &[0.0, 1.0, 2.5, 8.0]),
            Some(vec![0.0, 2.0, 3.0, 0.0])
        );
        assert_eq!(counts(&[], &[0.0]), None);
    }
}
