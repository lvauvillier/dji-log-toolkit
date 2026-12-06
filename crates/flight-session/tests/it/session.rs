use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use flight_import::dji::{Keychains, KeychainsRequest};
use flight_import::{BoxFuture, KeychainError, KeychainProvider};
use flight_session::{commands, Call, Caller, ErrorCode, Session, Source};
use pollster::block_on;
use serde_json::{json, Value};

fn source(name: &str) -> Source {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../dji-log-parser/tests/fixtures")
        .join(name);
    Source {
        name: name.to_owned(),
        bytes: fs::read(path).unwrap(),
    }
}

fn session() -> Session {
    Session::new()
}

fn run(session: &mut Session, id: &str, params: Value) -> Value {
    block_on(session.run(Call::new(id, params).from(Caller::Host))).unwrap()
}

/// A session with the Spark fixture open: 304 s, one flight, tips and a warning
fn open() -> Session {
    let mut session = session();
    let call = Call::new("flight_open", json!({})).with_source(source("v11_spark.txt"));
    let opened = block_on(session.run(call)).unwrap();
    assert_eq!(opened["name"], "v11_spark.txt");
    session
}

#[test]
fn commands_need_an_open_flight() {
    let mut session = session();
    let error = block_on(session.run(Call::new("playback_seek", json!({ "t": 3 })))).unwrap_err();
    assert_eq!(error.code, ErrorCode::Unavailable);
    assert!(error.fix.is_some());
    let spec = commands().find(|c| c.id == "channel_list").unwrap();
    assert!(session.availability(spec).is_err());

    let error = block_on(session.run(Call::new("no_such_command", json!({})))).unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownCommand);
}

#[test]
fn an_opened_flight_has_a_summary_and_channels_with_unique_ids() {
    let mut session = open();
    let summary = run(&mut session, "flight_summary", json!({}));
    assert_eq!(summary["summary"]["takeoffs"], 1);
    assert_eq!(summary["meta"]["aircraft"]["model"], "Spark");

    let channels = run(&mut session, "channel_list", json!({}));
    let ids: Vec<&str> = channels["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"height_above_takeoff"));
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
}

#[test]
fn channel_values_are_reduced_to_the_points_asked() {
    let mut session = open();
    let values = run(
        &mut session,
        "channel_values",
        json!({ "channel": "height_above_takeoff", "from": "10", "to": 200, "max_points": 100 }),
    );
    assert_eq!(values["unit"], "m");
    assert!(values["returned"].as_u64().unwrap() <= 100);
    assert_eq!(values["reduced"], true);
    let t = values["t"].as_array().unwrap();
    assert!(t.first().unwrap().as_f64().unwrap() >= 10.0);
    assert!(t.windows(2).all(|w| w[0].as_f64() <= w[1].as_f64()));
    // The maximum survives the reduction
    let max = values["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_f64)
        .fold(f64::MIN, f64::max);
    let all = run(
        &mut session,
        "channel_values",
        json!({ "channel": "height_above_takeoff", "from": 10, "to": 200, "max_points": 20000 }),
    );
    let all_max = all["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_f64)
        .fold(f64::MIN, f64::max);
    assert_eq!(max, all_max);

    let error = block_on(session.run(Call::new(
        "channel_values",
        json!({ "channel": "no_such_channel" }),
    )))
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn the_playhead_moves_with_seek_play_and_events() {
    let mut session = open();
    assert_eq!(
        run(&mut session, "playback_seek", json!({ "t": 1e9 }))["t"],
        304.1
    );
    assert_eq!(
        run(&mut session, "playback_seek", json!({ "t": "100" }))["t"],
        100.0
    );

    run(&mut session, "playback_set_speed", json!({ "speed": 50 }));
    assert_eq!(session.speed(), 10.0);
    run(&mut session, "playback_play", json!({}));
    assert!(session.tick(1.0));
    assert_eq!(session.playhead(), 110.0);
    // Played to the end, the playback stops
    session.tick(100.0);
    assert!(!session.is_playing() && session.playhead() == 304.1);

    run(&mut session, "playback_seek", json!({ "t": 0 }));
    let step = run(
        &mut session,
        "playback_step_event",
        json!({ "direction": "next", "kind": "takeoff" }),
    );
    assert_eq!(step["event"]["kind"], "takeoff");
    assert_eq!(session.playhead(), step["t"].as_f64().unwrap());

    let mode = run(
        &mut session,
        "playback_step_flight_mode",
        json!({ "direction": "next" }),
    );
    assert_eq!(mode["flight_mode"], "Atti");
    assert_eq!(session.playhead(), mode["t"].as_f64().unwrap());
    let back = run(
        &mut session,
        "playback_step_flight_mode",
        json!({ "direction": "previous" }),
    );
    assert_eq!(back["flight_mode"], "Takeoff");
    assert!(back["t"].as_f64().unwrap() < mode["t"].as_f64().unwrap());
    assert_eq!(session.playhead(), back["t"].as_f64().unwrap());

    let telemetry = run(&mut session, "telemetry_at", json!({}));
    assert_eq!(telemetry["states"]["motors_on"], "On");
    assert!(telemetry["values"]["height_above_takeoff"].is_number());
}

#[test]
fn events_are_listed_by_page() {
    let mut session = open();
    let first = run(&mut session, "event_list", json!({ "limit": 3 }));
    let total = first["total"].as_u64().unwrap();
    assert!(total > 3);
    assert_eq!(first["events"].as_array().unwrap().len(), 3);
    assert_eq!(first["next_offset"], 3);

    let tips = run(
        &mut session,
        "event_list",
        json!({ "kind": "tip", "limit": 1000 }),
    );
    assert!(tips["events"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["kind"] == "tip" && e["message"].is_string()));
    assert_eq!(tips["next_offset"], Value::Null);
}

#[test]
fn an_encrypted_log_without_key_is_a_pending_error() {
    let mut session = session();
    let call = Call::new("flight_open", json!({})).with_source(source("v14_mini4pro.txt"));
    let error = block_on(session.run(call)).unwrap_err();
    assert_eq!(error.code, ErrorCode::Pending);
    assert!(error.retryable());
    assert!(error.for_people().contains("DJI API key"));
    assert!(session.flight().is_none());
}

/// The keychains of the v14 fixture, as the DJI API would give them
fn fixture_keychains() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../dji-log-parser/tests/fixtures/v14_mini4pro.keychains.json");
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

struct FixtureKeychains;

impl KeychainProvider for FixtureKeychains {
    fn fetch<'a>(
        &'a self,
        requests: &'a [KeychainsRequest],
    ) -> BoxFuture<'a, Result<Keychains, KeychainError>> {
        Box::pin(async move {
            assert!(!requests.is_empty());
            Ok(serde_json::from_value(fixture_keychains()).unwrap())
        })
    }
}

#[test]
fn an_encrypted_log_opens_with_the_keychains_given() {
    let mut session = session();
    let call = Call::new("flight_open", json!({ "keychains": fixture_keychains() }))
        .with_source(source("v14_mini4pro.txt"));
    let opened = block_on(session.run(call)).unwrap();
    assert_eq!(opened["name"], "v14_mini4pro.txt");
    assert!(session.flight().is_some());

    let call = Call::new("flight_open", json!({ "keychains": "not keychains" }))
        .with_source(source("v14_mini4pro.txt"));
    let error = block_on(session.run(call)).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams);
}

#[test]
fn an_encrypted_log_opens_with_the_keychains_of_the_provider() {
    let mut session = session();
    session.set_keychains(Arc::new(FixtureKeychains));
    let call = Call::new("flight_open", json!({})).with_source(source("v14_mini4pro.txt"));
    block_on(session.run(call)).unwrap();
    assert!(session.flight().is_some());
}

#[test]
fn a_file_of_no_known_format_is_an_error() {
    let mut session = session();
    let call = Call::new("flight_open", json!({})).with_source(Source {
        name: "notes.md".to_owned(),
        bytes: b"# Notes".to_vec(),
    });
    let error = block_on(session.run(call)).unwrap_err();
    assert_eq!(error.code, ErrorCode::UnknownFormat);
    assert!(error.message.contains("notes.md"));
}

#[test]
fn a_flight_given_by_the_host_opens_without_a_file() {
    let log = open().flight().cloned().unwrap();
    let mut session = session();
    session.set_flight(log);
    let summary = run(&mut session, "flight_summary", json!({}));
    assert_eq!(summary["meta"]["aircraft"]["model"], "Spark");
    run(&mut session, "flight_close", json!({}));
    assert!(session.flight().is_none());
}

#[test]
fn read_only_commands_change_nothing() {
    for spec in commands() {
        let reads = spec.id.ends_with("_list")
            || spec.id.ends_with("_summary")
            || spec.id.ends_with("_values")
            || spec.id.ends_with("_at")
            // The content is returned: the caller writes the file
            || spec.id.ends_with("_export");
        assert_eq!(spec.effects.is_read_only(), reads, "{}", spec.id);
    }
}

#[test]
fn the_flight_exports_in_each_format() {
    let mut session = open();
    let content = |session: &mut Session, format: &str| {
        let export = run(session, "flight_export", json!({ "format": format }));
        assert_eq!(export["extension"], format);
        export["content"].as_str().unwrap().to_owned()
    };
    assert!(content(&mut session, "gpx").contains("<trkpt"));
    assert!(content(&mut session, "kml").contains("<LineString>"));
    assert!(content(&mut session, "geojson").contains("\"LineString\""));
    let csv = content(&mut session, "csv");
    assert!(csv.starts_with("time_s,date_time,"));
    // A header, then a row per frame
    assert!(csv.lines().count() > 100);

    let error =
        block_on(session.run(Call::new("flight_export", json!({ "format": "pdf" })))).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidParams);
}

#[test]
fn the_journal_tells_what_changed_once() {
    let mut session = open();
    let opened = session.changes();
    assert!(opened.flight);
    assert!(session.changes().is_empty());

    run(&mut session, "playback_seek", json!({ "t": 10 }));
    run(&mut session, "playback_seek", json!({ "t": 20 }));
    run(&mut session, "playback_set_speed", json!({ "speed": 2 }));
    let changes = session.changes();
    assert!(changes.playhead && changes.speed);
    assert!(!changes.playing && !changes.flight && !changes.selection);

    // The same value again is no change
    run(&mut session, "playback_set_speed", json!({ "speed": 2 }));
    assert!(session.changes().is_empty());

    run(&mut session, "playback_play", json!({}));
    session.tick(1.0);
    let changes = session.changes();
    assert!(changes.playing && changes.playhead);

    session.close_flight();
    assert!(session.changes().flight);
}
