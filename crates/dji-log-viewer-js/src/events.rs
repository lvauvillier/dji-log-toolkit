//! The viewer's events as a page gets them: a name in snake case and a JSON object

use dji_log_viewer::ui::widgets::Tone;
use dji_log_viewer::Event;
use flight_session::CommandError;
use serde_json::{json, Value};

/// Its name and what it carries; `None` for an event of a newer viewer this version doesn't know
pub fn page_event(event: &Event) -> Option<(&'static str, Value)> {
    let error = |error: &CommandError| json!({ "error": error });
    Some(match event {
        Event::Finished { id, result } => (
            "finished",
            match result {
                Ok(value) => json!({ "id": id, "ok": true, "result": value }),
                Err(error) => json!({ "id": id, "ok": false, "error": error }),
            },
        ),
        Event::Notified { message, tone } => (
            "notified",
            json!({ "message": message, "tone": tone_name(*tone) }),
        ),
        Event::FlightLoaded => ("flight_loaded", json!({})),
        Event::FlightClosed => ("flight_closed", json!({})),
        Event::FlightFailed { error: e } => ("flight_failed", error(e)),
        Event::KeychainsNeeded { error: e } => ("keychains_needed", error(e)),
        Event::PlayheadChanged { t } => ("playhead_changed", json!({ "t": t })),
        Event::PlayingChanged { playing } => ("playing_changed", json!({ "playing": playing })),
        Event::SpeedChanged { speed } => ("speed_changed", json!({ "speed": speed })),
        Event::SelectionChanged { selection } => (
            "selection_changed",
            json!({ "selection": selection.as_ref().map(|range| [range.start, range.end]) }),
        ),
        Event::LayoutChanged { index, name } => {
            ("layout_changed", json!({ "index": index, "name": name }))
        }
        Event::StateChanged => ("state_changed", json!({})),
        _ => return None,
    })
}

fn tone_name(tone: Tone) -> &'static str {
    match tone {
        Tone::Neutral => "neutral",
        Tone::Accent => "accent",
        Tone::Warning => "warning",
        Tone::Error => "error",
    }
}

/// The names a page may listen to
pub const NAMES: [&str; 13] = [
    "finished",
    "notified",
    "flight_loaded",
    "flight_closed",
    "flight_failed",
    "keychains_needed",
    "playhead_changed",
    "playing_changed",
    "speed_changed",
    "selection_changed",
    "layout_changed",
    "state_changed",
    // Every event, with its name
    "*",
];

#[cfg(test)]
mod tests {
    use flight_session::ErrorCode;

    use super::*;

    #[test]
    fn events_have_their_names_and_values() {
        let (name, value) = page_event(&Event::SelectionChanged {
            selection: Some(1.0..2.5),
        })
        .unwrap();
        assert_eq!(name, "selection_changed");
        assert_eq!(value, json!({ "selection": [1.0, 2.5] }));

        let error = CommandError::new(ErrorCode::Pending, "encrypted").with_fix("a key");
        let (name, value) = page_event(&Event::Finished {
            id: "flight_open".into(),
            result: Err(error),
        })
        .unwrap();
        assert_eq!(name, "finished");
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], "pending");
        assert_eq!(value["error"]["fix"], "a key");
    }

    #[test]
    fn the_typings_name_every_event_and_command() {
        let typings = crate::TYPESCRIPT;
        for name in NAMES.iter().filter(|name| **name != "*") {
            assert!(typings.contains(&format!("\"{name}\"")), "{name}");
        }
        for spec in dji_log_viewer::commands::commands() {
            assert!(typings.contains(&format!("\"{}\"", spec.id)), "{}", spec.id);
        }
        for feature in dji_log_viewer::Feature::ALL {
            let name = serde_json::to_value(feature).unwrap();
            assert!(typings.contains(&name.to_string()), "{name}");
        }
    }
}
