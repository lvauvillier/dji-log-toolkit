//! The commands. Their ids are stable: never renamed, only added.

use std::sync::Arc;

use flight_export::Format;
use flight_import::dji::Keychains;
use flight_import::{ImportError, KeychainError, Opened};
use flight_model::{Channel, Event, EventFilter, EventKind, FlightLog};
use serde_json::{json, Value};

use crate::params::{integer, number, required_number, required_string, string};
use crate::session::work;
use crate::{Call, CommandError, CommandSpec, Effects, ErrorCode, Requires, Run, Session, Work};

const READ: Effects = Effects::IDEMPOTENT;
const PLAYBACK: Effects = Effects::SESSION.union(Effects::IDEMPOTENT);

/// Points returned by `channel_values` when not asked
const DEFAULT_POINTS: u64 = 1000;
const MAX_POINTS: u64 = 20_000;
/// Events returned by `event_list` when not asked
const DEFAULT_EVENTS: u64 = 100;

/// A command and how it runs
struct Command {
    spec: CommandSpec,
    run: Run,
}

static COMMANDS: &[Command] = &[
    Command {
        spec: CommandSpec {
        id: "flight_open",
        title: "Open a flight log",
        summary: "Imports a log file brought with the call and opens its flight. An encrypted log is read with the keychains given, else with those the keychain provider of the session fetches.",
        effects: Effects::SESSION.union(Effects::NETWORK),
        requires: Requires::Nothing,
        params: || {
            json!({
                "type": "object",
                "properties": {
                    "keychains": { "type": "array", "description": "The keychains of an encrypted log, as the DJI API gives them" }
                }
            })
        },
        },
        run: Run::Later(flight_open),
    },
    Command {
        spec: CommandSpec {
        id: "flight_close",
        title: "Close the flight",
        summary: "Closes the open flight.",
        effects: Effects::SESSION.union(Effects::IDEMPOTENT),
        requires: Requires::Nothing,
        params: || json!({ "type": "object", "properties": {} }),
        },
        run: Run::Now(|session, _| {
            session.close_flight();
            Ok(json!({}))
        }),
    },
    Command {
        spec: CommandSpec {
        id: "flight_export",
        title: "Export the flight",
        summary: "The open flight as a file for other tools: its track in GPX, KML or GeoJSON, or all its channels in CSV, one row per frame. Returns the file's content and extension, for the caller to save.",
        effects: READ.union(Effects::LOG_CONTENT),
        requires: Requires::OpenFlight,
        params: || {
            json!({
                "type": "object",
                "properties": {
                    "format": { "type": "string", "enum": Format::ALL.map(Format::id) },
                    "name": { "type": "string", "description": "Name of the track, in GPX and KML; the aircraft's by default" },
                    "channels": { "type": "array", "items": { "type": "string" }, "description": "In CSV, only these channels, by id, in this order; all of them by default" },
                    "serials": { "type": "boolean", "description": "Whether the serial numbers of the aircraft and its camera are in the file (GeoJSON); true by default" }
                },
                "required": ["format"]
            })
        },
        },
        run: Run::Later(flight_export),
    },
    Command {
        spec: CommandSpec {
        id: "flight_summary",
        title: "Summary of the flight",
        summary: "Totals, maxima, phases and metadata of the open flight.",
        effects: READ.union(Effects::LOG_CONTENT),
        requires: Requires::OpenFlight,
        params: || json!({ "type": "object", "properties": {} }),
        },
        run: Run::Now(flight_summary),
    },
    Command {
        spec: CommandSpec {
        id: "channel_list",
        title: "List the channels",
        summary: "The channels the open flight has, with their unit.",
        effects: READ,
        requires: Requires::OpenFlight,
        params: || json!({ "type": "object", "properties": {} }),
        },
        run: Run::Now(channel_list),
    },
    Command {
        spec: CommandSpec {
        id: "channel_values",
        title: "Values of a channel",
        summary: "The values of a sampled channel over a range of time, reduced to a number of points that keeps the minima and maxima.",
        effects: READ,
        requires: Requires::OpenFlight,
        params: || {
            json!({
                "type": "object",
                "properties": {
                    "channel": { "type": "string", "description": "Id from channel_list" },
                    "from": { "type": "number", "description": "Seconds since the start of the log" },
                    "to": { "type": "number", "description": "Seconds since the start of the log" },
                    "max_points": { "type": "integer", "default": DEFAULT_POINTS, "maximum": MAX_POINTS }
                },
                "required": ["channel"]
            })
        },
        },
        run: Run::Now(channel_values),
    },
    Command {
        spec: CommandSpec {
        id: "telemetry_at",
        title: "Telemetry at a time",
        summary: "The value of every channel at a time, the playhead when not given.",
        effects: READ.union(Effects::LOG_CONTENT),
        requires: Requires::OpenFlight,
        params: || {
            json!({
                "type": "object",
                "properties": { "t": { "type": "number", "description": "Seconds since the start of the log" } }
            })
        },
        },
        run: Run::Now(telemetry_at),
    },
    Command {
        spec: CommandSpec {
        id: "event_list",
        title: "List the events",
        summary: "Tips, warnings, photos, videos, takeoffs and landings, in a range of time.",
        effects: READ.union(Effects::LOG_CONTENT),
        requires: Requires::OpenFlight,
        params: || {
            json!({
                "type": "object",
                "properties": {
                    "from": { "type": "number" },
                    "to": { "type": "number" },
                    "kind": { "type": "string", "enum": EVENT_KINDS.iter().map(|(id, _)| *id).collect::<Vec<_>>() },
                    "offset": { "type": "integer", "default": 0 },
                    "limit": { "type": "integer", "default": DEFAULT_EVENTS }
                }
            })
        },
        },
        run: Run::Now(event_list),
    },
    Command {
        spec: CommandSpec {
        id: "playback_seek",
        title: "Seek",
        summary: "Moves the playhead to a time.",
        effects: PLAYBACK,
        requires: Requires::OpenFlight,
        params: || {
            json!({
                "type": "object",
                "properties": { "t": { "type": "number", "description": "Seconds since the start of the log" } },
                "required": ["t"]
            })
        },
        },
        run: Run::Now(|session, call| {
            let t = required_number(&call.params, "t")?;
            Ok(json!({ "t": session.seek(t) }))
        }),
    },
    Command {
        spec: CommandSpec {
        id: "playback_play",
        title: "Play",
        summary: "Plays the flight from the playhead.",
        effects: PLAYBACK,
        requires: Requires::OpenFlight,
        params: || json!({ "type": "object", "properties": {} }),
        },
        run: Run::Now(|session, _| {
            session.set_playing(true);
            Ok(json!({ "t": session.playhead() }))
        }),
    },
    Command {
        spec: CommandSpec {
        id: "playback_pause",
        title: "Pause",
        summary: "Stops the playback at the playhead.",
        effects: PLAYBACK,
        requires: Requires::OpenFlight,
        params: || json!({ "type": "object", "properties": {} }),
        },
        run: Run::Now(|session, _| {
            session.set_playing(false);
            Ok(json!({ "t": session.playhead() }))
        }),
    },
    Command {
        spec: CommandSpec {
        id: "playback_set_speed",
        title: "Playback speed",
        summary: "Sets the speed of the playback, from 0.1 to 10 times real time.",
        effects: PLAYBACK,
        requires: Requires::Nothing,
        params: || {
            json!({
                "type": "object",
                "properties": { "speed": { "type": "number", "minimum": 0.1, "maximum": 10 } },
                "required": ["speed"]
            })
        },
        },
        run: Run::Now(|session, call| {
            let speed = required_number(&call.params, "speed")?;
            Ok(json!({ "speed": session.set_speed(speed) }))
        }),
    },
    Command {
        spec: CommandSpec {
        id: "playback_step_event",
        title: "Next or previous event",
        summary: "Moves the playhead to the next or previous event, of a kind if given.",
        effects: PLAYBACK,
        requires: Requires::OpenFlight,
        params: || {
            json!({
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "enum": ["next", "previous"] },
                    "kind": { "type": "string", "enum": EVENT_KINDS.iter().map(|(id, _)| *id).collect::<Vec<_>>() }
                },
                "required": ["direction"]
            })
        },
        },
        run: Run::Now(playback_step_event),
    },
    Command {
        spec: CommandSpec {
        id: "playback_step_flight_mode",
        title: "Next or previous flight mode",
        summary: "Moves the playhead to the next or previous change of flight mode.",
        effects: PLAYBACK,
        requires: Requires::OpenFlight,
        params: || {
            json!({
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "enum": ["next", "previous"] }
                },
                "required": ["direction"]
            })
        },
        },
        run: Run::Now(playback_step_flight_mode),
    },
    Command {
        spec: CommandSpec {
        id: "selection_set",
        title: "Select a range",
        summary: "Selects a range of time of the flight.",
        effects: PLAYBACK,
        requires: Requires::OpenFlight,
        params: || {
            json!({
                "type": "object",
                "properties": { "from": { "type": "number" }, "to": { "type": "number" } },
                "required": ["from", "to"]
            })
        },
        },
        run: Run::Now(|session, call| {
            let from = required_number(&call.params, "from")?;
            let to = required_number(&call.params, "to")?;
            let range = from.min(to)..from.max(to);
            session.set_selection(Some(range.clone()));
            Ok(json!({ "from": range.start, "to": range.end }))
        }),
    },
    Command {
        spec: CommandSpec {
        id: "selection_clear",
        title: "Clear the selection",
        summary: "Clears the selected range.",
        effects: PLAYBACK,
        requires: Requires::Nothing,
        params: || json!({ "type": "object", "properties": {} }),
        },
        run: Run::Now(|session, _| {
            session.set_selection(None);
            Ok(json!({}))
        }),
    },
];

/// The commands of a session
pub fn commands() -> impl Iterator<Item = &'static CommandSpec> {
    COMMANDS.iter().map(|command| &command.spec)
}

/// A command by its id
pub fn command(id: &str) -> Option<&'static CommandSpec> {
    commands().find(|spec| spec.id == id)
}

/// How a command runs
pub(crate) fn run_of(id: &str) -> Option<&'static Run> {
    COMMANDS
        .iter()
        .find(|command| command.spec.id == id)
        .map(|command| &command.run)
}

const EVENT_KINDS: &[(&str, EventKind)] = &[
    ("tip", EventKind::Tip),
    ("warning", EventKind::Warning),
    ("photo", EventKind::Photo),
    ("video_start", EventKind::VideoStart),
    ("video_stop", EventKind::VideoStop),
    ("takeoff", EventKind::Takeoff),
    ("landing", EventKind::Landing),
    ("low_battery", EventKind::LowBattery),
    ("critical_battery", EventKind::CriticalBattery),
];

fn event_kind(params: &Value) -> Result<Option<EventKind>, CommandError> {
    let Some(kind) = string(params, "kind")? else {
        return Ok(None);
    };
    EVENT_KINDS
        .iter()
        .find(|(id, _)| *id == kind)
        .map(|(_, kind)| Some(*kind))
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::InvalidParams,
                format!("unknown event kind `{kind}`"),
            )
        })
}

fn kind_id(kind: EventKind) -> &'static str {
    EVENT_KINDS
        .iter()
        .find(|(_, k)| *k == kind)
        .map_or("other", |(id, _)| id)
}

fn flight(session: &Session) -> &Arc<FlightLog> {
    session
        .flight()
        .expect("checked by the availability of the command")
}

/// Imports the file of the call, with no backend: the keychains of an encrypted log are those
/// given, else those the session's provider fetches
fn flight_open(session: &Session, call: Call) -> Result<Work, CommandError> {
    let source = call.source.ok_or_else(|| {
        CommandError::new(ErrorCode::InvalidParams, "no file brought with the call")
    })?;
    let known: Option<Keychains> = match call.params.get("keychains") {
        None | Some(Value::Null) => None,
        Some(keychains) => Some(serde_json::from_value(keychains.clone()).map_err(|_| {
            CommandError::new(
                ErrorCode::InvalidParams,
                "`keychains` must be the keychains of the log, as the DJI API gives them",
            )
        })?),
    };
    let provider = session.keychains();
    Ok(work(async move {
        match flight_import::open(&source, known, &*provider).await {
            Ok(Opened::Flight { log, .. }) => {
                let log = Arc::from(log);
                let name = source.name;
                Ok(Box::new(move |session: &mut Session| {
                    session.set_flight(log);
                    Ok(json!({ "name": name }))
                }) as crate::Apply)
            }
            Ok(Opened::Waiting(error)) => Err(waiting(&error)),
            Err(error) => Err(import_error(&source.name, &error)),
        }
    }))
}

/// Why a log waits for its keychains, and what to do
pub fn waiting(error: &KeychainError) -> CommandError {
    match error {
        KeychainError::NoKey => CommandError::new(
            ErrorCode::Pending,
            "This log is encrypted, and its keys must be fetched from DJI.",
        )
        .with_fix("Give the keychains of the log, or a DJI API key."),
        KeychainError::Api(error) => CommandError::new(
            ErrorCode::Pending,
            format!("The keys of this log could not be fetched from DJI: {error}."),
        )
        .with_fix("Check the DJI API key, and the network."),
    }
}

/// Why the file `name` couldn't be imported
fn import_error(name: &str, error: &ImportError) -> CommandError {
    match error {
        ImportError::UnknownFormat => CommandError::new(
            ErrorCode::UnknownFormat,
            format!("the format of {name} isn't known"),
        )
        .with_fix("Open a DJI flight record (.txt)."),
        ImportError::NeedsKeychains => waiting(&KeychainError::NoKey),
        error => CommandError::new(ErrorCode::Parse, format!("{name} can't be read: {error}")),
    }
}

/// The content of an export, made off the UI thread: a long flight's CSV takes a while
fn flight_export(session: &Session, call: Call) -> Result<Work, CommandError> {
    let format = Format::from_id(required_string(&call.params, "format")?).ok_or_else(|| {
        CommandError::new(
            ErrorCode::InvalidParams,
            "`format` must be gpx, kml, geojson or csv",
        )
    })?;
    let log = Arc::clone(flight(session));
    let channels = match call.params.get("channels") {
        None | Some(Value::Null) => None,
        Some(Value::Array(ids)) => Some(
            ids.iter()
                .map(|id| {
                    id.as_str()
                        .and_then(|id| log.channels().find(|c| c.id() == id))
                        .ok_or_else(|| {
                            CommandError::new(
                                ErrorCode::InvalidParams,
                                format!("`channels` has {id}, not a channel of this flight"),
                            )
                        })
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(_) => {
            return Err(CommandError::new(
                ErrorCode::InvalidParams,
                "`channels` must be a list of channel ids",
            ))
        }
    };
    let serials = match call.params.get("serials") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(serials)) => *serials,
        Some(_) => {
            return Err(CommandError::new(
                ErrorCode::InvalidParams,
                "`serials` must be true or false",
            ))
        }
    };
    let name = string(&call.params, "name")?
        .map(str::to_owned)
        .or_else(|| log.meta.aircraft.name.clone())
        .unwrap_or_else(|| "Flight".to_owned());
    Ok(work(async move {
        let content = match (format, &channels) {
            (Format::Csv, Some(channels)) => flight_export::csv_of(&log, Some(channels))
                .map_err(|error| error.to_string())
                .and_then(|bytes| String::from_utf8(bytes).map_err(|error| error.to_string())),
            (Format::GeoJson, _) if !serials => {
                let mut properties = flight_export::properties(&log);
                flight_export::leave_out_serials(&mut properties);
                Ok(flight_export::geojson(&log, properties).to_string())
            }
            _ => format.content(&log, &name),
        }
        .map_err(|error| {
            CommandError::new(ErrorCode::Internal, format!("the export failed: {error}"))
        })?;
        Ok(Box::new(move |_: &mut Session| {
            Ok(json!({ "format": format.id(), "extension": format.id(), "content": content }))
        }) as crate::Apply)
    }))
}

fn flight_summary(session: &mut Session, _call: &Call) -> Result<Value, CommandError> {
    let log = flight(session);
    Ok(json!({
        "summary": log.summary,
        "meta": log.meta,
        "phases": log.phases.iter().map(|(range, phase)| json!({
            "phase": phase, "from": range.start, "to": range.end
        })).collect::<Vec<_>>(),
    }))
}

fn channel_list(session: &mut Session, _call: &Call) -> Result<Value, CommandError> {
    let log = flight(session);
    let channels: Vec<Value> = log
        .channels()
        .map(|channel| {
            let info = channel.info();
            json!({
                "id": channel.id(),
                "label": channel.label(),
                "description": channel.description(),
                "kind": info.kind,
                "quantity": info.quantity,
                "unit": info.quantity.unit(),
                "precision": info.precision,
            })
        })
        .collect();
    Ok(json!({ "channels": channels }))
}

/// A channel of the flight by its id
fn find_channel(log: &FlightLog, id: &str) -> Result<Channel, CommandError> {
    log.channels()
        .find(|channel| channel.id() == id)
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                format!("the flight has no channel `{id}`"),
            )
            .with_fix("See channel_list for the channels of the flight.")
        })
}

fn channel_values(session: &mut Session, call: &Call) -> Result<Value, CommandError> {
    let log = flight(session);
    let id = required_string(&call.params, "channel")?;
    let channel = find_channel(log, id)?;
    let Some(series) = log.series(channel) else {
        return Err(CommandError::new(
            ErrorCode::InvalidParams,
            format!("`{id}` is a state: see telemetry_at or the summary"),
        ));
    };
    let t = &log.timeline.t;
    let from = number(&call.params, "from")?.unwrap_or(f64::NEG_INFINITY);
    let to = number(&call.params, "to")?.unwrap_or(f64::INFINITY);
    let max_points = integer(&call.params, "max_points")?
        .unwrap_or(DEFAULT_POINTS)
        .clamp(2, MAX_POINTS) as usize;

    let start = t.partition_point(|time| *time < from);
    let end = t.partition_point(|time| *time <= to);
    let frames: Vec<usize> = (start..end).collect();
    let picked = reduce(&frames, max_points, |i| series.get(i));
    Ok(json!({
        "channel": id,
        "unit": channel.info().quantity.unit(),
        "t": picked.iter().map(|i| t[*i]).collect::<Vec<_>>(),
        // NaN, a missing value, is null in JSON
        "values": picked.iter().map(|i| series.get(*i)).collect::<Vec<_>>(),
        "total": frames.len(),
        "returned": picked.len(),
        "reduced": picked.len() < frames.len(),
    }))
}

/// Picks at most `max` frames, keeping the minimum and maximum of each bucket, in time order
fn reduce(frames: &[usize], max: usize, value: impl Fn(usize) -> f64) -> Vec<usize> {
    if frames.len() <= max {
        return frames.to_vec();
    }
    let buckets = (max / 2).max(1);
    let size = frames.len().div_ceil(buckets);
    let mut picked = Vec::with_capacity(buckets * 2);
    for chunk in frames.chunks(size) {
        let by_value = |a: &&usize, b: &&usize| value(**a).total_cmp(&value(**b));
        let values = chunk.iter().filter(|i| !value(**i).is_nan());
        match (values.clone().min_by(by_value), values.max_by(by_value)) {
            (Some(min), Some(max)) => {
                picked.push(*min.min(max));
                if min != max {
                    picked.push(*min.max(max));
                }
            }
            // All missing: keep one, so that lines break there
            _ => picked.push(chunk[0]),
        }
    }
    picked
}

fn telemetry_at(session: &mut Session, call: &Call) -> Result<Value, CommandError> {
    let t = number(&call.params, "t")?.unwrap_or(session.playhead());
    let log = flight(session);
    let values: serde_json::Map<String, Value> = log
        .series
        .keys()
        .map(|channel| (channel.id(), json!(log.value_at(*channel, t))))
        .collect();
    let states: serde_json::Map<String, Value> = log
        .states
        .keys()
        .filter_map(|channel| {
            let state = log.state_at(*channel, t)?;
            Some((channel.id(), json!(state.label)))
        })
        .collect();
    Ok(json!({
        "t": t,
        "date_time": log.timeline.date_time(t),
        "phase": log.phase_at(t),
        "values": values,
        "states": states,
    }))
}

fn event_json(event: &Event) -> Value {
    json!({
        "t": event.t,
        "kind": kind_id(event.kind),
        "severity": event.severity,
        "message": event.message,
    })
}

fn event_list(session: &mut Session, call: &Call) -> Result<Value, CommandError> {
    let log = flight(session);
    let from = number(&call.params, "from")?.unwrap_or(f64::NEG_INFINITY);
    let to = number(&call.params, "to")?.unwrap_or(f64::INFINITY);
    let kind = event_kind(&call.params)?;
    let offset = integer(&call.params, "offset")?.unwrap_or(0) as usize;
    let limit = integer(&call.params, "limit")?.unwrap_or(DEFAULT_EVENTS) as usize;

    let matching: Vec<&Event> = log
        .events
        .iter()
        .filter(|e| (from..=to).contains(&e.t) && kind.is_none_or(|k| e.kind == k))
        .collect();
    let page: Vec<Value> = matching
        .iter()
        .skip(offset)
        .take(limit)
        .map(|e| event_json(e))
        .collect();
    let next = offset + page.len();
    Ok(json!({
        "events": page,
        "total": matching.len(),
        "next_offset": (next < matching.len()).then_some(next),
    }))
}

fn playback_step_event(session: &mut Session, call: &Call) -> Result<Value, CommandError> {
    let filter = event_kind(&call.params)?.map_or(EventFilter::Any, EventFilter::Kind);
    let t = session.playhead();
    let log = Arc::clone(flight(session));
    let event = match required_string(&call.params, "direction")? {
        "next" => log.next_event_after(t, filter),
        "previous" => log.previous_event_before(t, filter),
        other => {
            return Err(CommandError::new(
                ErrorCode::InvalidParams,
                format!("`direction` must be next or previous, not `{other}`"),
            ))
        }
    };
    match event {
        Some(event) => {
            session.seek(event.t);
            Ok(json!({ "t": event.t, "event": event_json(event) }))
        }
        None => Ok(json!({ "t": t, "event": null })),
    }
}

fn playback_step_flight_mode(session: &mut Session, call: &Call) -> Result<Value, CommandError> {
    let t = session.playhead();
    let log = Arc::clone(flight(session));
    let change = match required_string(&call.params, "direction")? {
        "next" => log.next_state_change_after(Channel::FlightMode, t),
        "previous" => log.previous_state_change_before(Channel::FlightMode, t),
        other => {
            return Err(CommandError::new(
                ErrorCode::InvalidParams,
                format!("`direction` must be next or previous, not `{other}`"),
            ))
        }
    };
    match change {
        Some((at, mode)) => {
            session.seek(at);
            Ok(json!({ "t": at, "flight_mode": mode.label }))
        }
        None => Ok(json!({ "t": t, "flight_mode": null })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_in_snake_case() {
        let mut ids: Vec<&str> = COMMANDS.iter().map(|c| c.spec.id).collect();
        for id in &ids {
            assert!(
                id.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                    && id.contains('_'),
                "{id}"
            );
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len());
    }

    #[test]
    fn params_are_objects() {
        for spec in commands() {
            assert_eq!((spec.params)()["type"], "object", "{}", spec.id);
        }
    }

    #[test]
    fn reduce_keeps_the_extremes_in_time_order() {
        let values = [0.0, 5.0, 1.0, -3.0, 2.0, 2.0, 9.0, 0.0];
        let frames: Vec<usize> = (0..values.len()).collect();
        let picked = reduce(&frames, 4, |i| values[i]);
        // Two buckets: the maximum and the minimum of each, in time order
        assert_eq!(picked, [1, 3, 6, 7]);
        assert_eq!(reduce(&frames, 100, |i| values[i]), frames);
    }
}
